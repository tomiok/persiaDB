//! A kill in the middle of acknowledged work (SPEC §8.6, §12.2): `kill -9` while clients create, drop, commit, list,
//! put, delete and get; then the database opens again, has every collection whose create was answered, none whose
//! drop was answered, every document of an answered `Put` stream unless a later `Delete` named it, none an answered
//! `Delete` named unless a later `Put` held it, a prefix of a stream that was not answered, no collection nobody
//! asked for, and a commit no older than any a response named.
//!
//! Acknowledged means that the response arrived. What a kill cannot show is not asserted. SIGKILL keeps the page
//! cache, so nothing here says that a sync ran, or that an answered put survives a power loss: that half is the
//! engine's simulated files and `crates/persia/tests/put_crash.rs`. No commit is read off a document: a `Put` asks
//! for none, its `manifest_seq` may or may not include it, and an open replays the log. No message is whole or
//! absent: a crash may keep a prefix of a batch, so a stream that got no answer left a prefix of its documents, of
//! any length from none to all. And a killed server sends no count.

use super::*;

/// What is known of a collection name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    /// Its create was answered.
    Present,
    /// Its drop was answered.
    Absent,
    /// A create or a drop of it was sent and never answered: the kill came first. Either state is right, and
    /// the next listing says which.
    InDoubt,
}

/// A write of documents that was sent and never answered: the kill came first.
#[derive(Debug)]
enum Doubt {
    /// A `Delete`: the document is as it was, or gone.
    Delete(Place),
    /// A `Put` stream: its documents in the order sent, each with its version. The server put a prefix of them.
    Stream(Vec<(Place, u64)>),
}

/// What the scenario did with documents, for its report.
#[derive(Debug, Default)]
struct Tally {
    /// The `Put` streams and the `Delete`s that were answered, and the `Get`s that were compared.
    streams: usize,
    deletes: usize,
    gets: usize,
    /// The streams that got no answer, by what the next server read of them: nothing, a part, all.
    unanswered: [usize; 3],
    /// The `Delete`s that got no answer: how many, and how many of them the next server had applied.
    deletes_in_doubt: (usize, usize),
}

/// What the answers so far say the database holds.
#[derive(Debug, Default)]
struct Model {
    names: BTreeMap<String, Known>,
    /// The largest `manifest_seq` any response carried.
    newest: u64,
    /// Every document a stream held, with the version the answers leave it at: none once its `Delete` was answered.
    /// A client writes only ids of its own, one call at a time, so the model needs no order between clients.
    documents: BTreeMap<Place, Option<u64>>,
    /// The write of documents that each client sent and has no answer to yet, by the client's number. The next
    /// server's reads settle it, as its listing settles a name in doubt: what a server that started reads stays
    /// read through the kills that follow, until a call writes that document again.
    in_doubt: BTreeMap<u64, Doubt>,
    tally: Tally,
}

impl Model {
    fn seen(&mut self, seq: u64) {
        self.newest = self.newest.max(seq);
    }

    /// Compares a listing and its `manifest_seq` with the model, and settles the names in doubt.
    fn check(&mut self, listed: &[String], seq: u64, context: &str) {
        assert_sorted_and_unique(listed, context);
        assert!(
            seq >= self.newest,
            "{context}: manifest_seq went back from {} to {seq}",
            self.newest
        );
        let listed: BTreeSet<&str> = listed.iter().map(String::as_str).collect();
        for name in &listed {
            assert!(
                self.names.contains_key(*name),
                "{context}: a collection nobody created: {name:?}"
            );
        }
        for (name, known) in &mut self.names {
            let found = listed.contains(name.as_str());
            match *known {
                Known::Present => {
                    assert!(found, "{context}: lost {name:?}, whose create was answered");
                }
                Known::Absent => assert!(
                    !found,
                    "{context}: {name:?} is back, whose drop was answered"
                ),
                Known::InDoubt => *known = if found { Known::Present } else { Known::Absent },
            }
        }
        self.seen(seq);
    }

    /// A client sends a write of documents: until the answer, the model holds it as in doubt.
    fn sending(&mut self, client: u64, doubt: Doubt) {
        if let Doubt::Stream(documents) = &doubt {
            for (place, _) in documents {
                self.documents.entry(place.clone()).or_insert(None);
            }
        }
        self.in_doubt.insert(client, doubt);
    }

    /// The write that `client` sent was answered: every document of the stream is put, or the document is deleted.
    fn answered(&mut self, client: u64) {
        match self.in_doubt.remove(&client) {
            Some(Doubt::Stream(documents)) => {
                self.tally.streams += 1;
                for (place, version) in documents {
                    self.documents.insert(place, Some(version));
                }
            }
            Some(Doubt::Delete(place)) => {
                self.tally.deletes += 1;
                self.documents.insert(place, None);
            }
            None => {}
        }
    }

    /// The text that the answers leave at `place`, as `Get` returns it.
    fn text(&self, place: &Place) -> Option<String> {
        let version = self.documents.get(place).copied().flatten()?;
        Some(at_version(&place.1, version))
    }

    /// The documents to ask a new server for: every one a stream held, in the collections that are `listed`. A
    /// collection that is not listed was dropped, and its documents went with it.
    fn places(&mut self, listed: &[String]) -> Vec<Place> {
        let is_listed = |collection: &String| listed.binary_search(collection).is_ok();
        self.documents
            .retain(|(collection, _), _| is_listed(collection));
        self.documents.keys().cloned().collect()
    }

    /// Compares what a server that just started reads, `found` for every place of [`Model::places`], with the
    /// model, and settles the writes in doubt.
    fn settle(&mut self, found: &BTreeMap<Place, Option<String>>, context: &str) {
        for doubt in std::mem::take(&mut self.in_doubt).into_values() {
            match doubt {
                Doubt::Stream(documents) => self.settle_stream(&documents, found, context),
                // As it was, which the comparison below holds it to, or gone.
                Doubt::Delete(place) => {
                    self.tally.deletes_in_doubt.0 += 1;
                    if found.get(&place) == Some(&None) {
                        self.tally.deletes_in_doubt.1 += 1;
                        self.documents.insert(place, None);
                    }
                }
            }
        }
        for place in self.documents.keys() {
            let (read, left) = (found.get(place).cloned().flatten(), self.text(place));
            match (&read, &left) {
                (None, Some(_)) => panic!(
                    "{context}: lost the document {place:?}, which an answered Put stream held: {left:?}"
                ),
                (Some(_), None) => panic!(
                    "{context}: the document {place:?} is back, whose Delete was answered: {read:?}"
                ),
                _ => assert_eq!(
                    read, left,
                    "{context}: {place:?} is not the text of the last answered Put stream that held it"
                ),
            }
        }
    }

    /// What the scenario did with documents, for its report.
    fn report(&self) -> String {
        let tally = &self.tally;
        // A round with no committing call that found no collection created one, named for it.
        let made = |name: &&String| name.ends_with("home");
        format!(
            "{} Put streams and {} Deletes answered, {} Gets compared, {} documents held at {} places; Put streams \
             with no answer, read back as nothing, a part, all: {:?}; Deletes with no answer: {} ({} applied); \
             collections created for a round with no committing call: {}",
            tally.streams,
            tally.deletes,
            tally.gets,
            self.documents.values().flatten().count(),
            self.documents.len(),
            tally.unanswered,
            tally.deletes_in_doubt.0,
            tally.deletes_in_doubt.1,
            self.names.keys().filter(made).count(),
        )
    }

    /// Settles a stream that got no answer: what the server reads at the stream's places is what the answers
    /// before it left there with a prefix of the stream's documents put over it, in the order sent, of any length
    /// from none to all. Never a document without the ones sent before it.
    fn settle_stream(
        &mut self,
        documents: &[(Place, u64)],
        found: &BTreeMap<Place, Option<String>>,
        context: &str,
    ) {
        let mut state: BTreeMap<&Place, Option<u64>> = documents
            .iter()
            .map(|(place, _)| (place, self.documents.get(place).copied().flatten()))
            .collect();
        // A place whose collection is not listed any more is not read, and holds the stream to nothing.
        let is_read = |state: &BTreeMap<&Place, Option<u64>>| {
            state.iter().all(|(place, version)| {
                let text = version.map(|version| at_version(&place.1, version));
                found.get(*place).is_none_or(|read| *read == text)
            })
        };
        let mut put = is_read(&state).then_some(0);
        for (sent, (place, version)) in documents.iter().enumerate() {
            state.insert(place, Some(*version));
            if is_read(&state) {
                put = Some(sent + 1);
            }
        }
        let Some(put) = put else {
            let read: Vec<_> = documents
                .iter()
                .map(|(place, _)| found.get(place))
                .collect();
            panic!(
                "{context}: a Put stream that got no answer left documents that are no prefix of it: it sent \
                 {documents:?}, and the server reads {read:?}"
            );
        };
        let outcome = usize::from(put > 0) + usize::from(put == documents.len());
        if let Some(count) = self.tally.unanswered.get_mut(outcome) {
            *count += 1;
        }
        for (place, version) in documents.iter().take(put) {
            self.documents.insert(place.clone(), Some(*version));
        }
    }
}

/// How many ids each client puts, in each collection: few, so that a stream often holds an id that an earlier
/// stream held, or that a `Delete` named.
const IDS: u64 = 8;

/// How many collections hold documents before the clients stop spreading them over more. It bounds the model, and
/// the time to read it back after every kill, however long the loop is.
const HOLDING: usize = 8;

/// What the clients of one round share.
struct Round {
    number: u64,
    /// No call of this round commits: no `Commit`, no create, no drop. What its kill keeps of an answered stream,
    /// it keeps with no commit after it: the kill comes within milliseconds, the idle flush is 10 seconds away,
    /// and documents this small fill no memtable.
    quiet: bool,
    /// Whether the kill also waits for an answered `Put` stream, whatever number of answers is drawn: in the round
    /// with no committing call that every loop has, so that every loop shows a stream kept with no commit after it.
    shows_a_stream: bool,
    /// The collections of earlier rounds that this round's clients put documents in. Nobody drops them: a client
    /// drops only what it created itself, in its own round.
    homes: Vec<String>,
    /// Whether a client also puts documents in the collections it creates in this round: while fewer than
    /// [`HOLDING`] collections hold documents.
    spread: bool,
    model: Arc<Mutex<Model>>,
    answers: Arc<AtomicUsize>,
    context: String,
}

/// One client: calls until the server stops answering. Each client creates and drops only names of its own, and
/// writes only ids of its own (`c<client>d<n>`, in any collection), so the model needs no order between clients.
struct Caller {
    client: Client,
    rng: Rng,
    me: u64,
    round: Arc<Round>,
    /// The collections it created in this round and did not drop.
    mine: Vec<String>,
    /// The newest seq it was given.
    last: u64,
}

impl Caller {
    async fn run(mut self) {
        for step in 0_u64.. {
            let answer = if self.round.quiet {
                self.call_without_a_commit(step).await
            } else {
                self.call(step).await
            };
            let seq = match answer {
                Ok(seq) => seq,
                Err(status) => return gone(&status, &self.round.context),
            };
            let (last, context) = (self.last, &self.round.context);
            assert!(
                seq >= last,
                "{context}: manifest_seq went back from {last} to {seq}"
            );
            self.last = seq;
            self.round.model.lock().unwrap().seen(seq);
            self.round.answers.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// One call of a round whose calls may commit. A call that has nothing to work on yet is a `Commit`.
    async fn call(&mut self, step: u64) -> Result<u64, Status> {
        let reaches = !(self.round.homes.is_empty() && self.own().is_empty());
        match self.rng.below(16) {
            0..=3 => self.create(step).await,
            4 | 5 if !self.mine.is_empty() => self.drop_one().await,
            6 => self.list().await,
            7 => self.stats().await,
            9..=12 if reaches => self.put(step).await,
            13 if reaches => self.delete().await,
            14 | 15 if reaches => self.get().await,
            _ => self.commit().await,
        }
    }

    /// One call of a round with no committing call: the documents go to the collections earlier rounds made.
    async fn call_without_a_commit(&mut self, step: u64) -> Result<u64, Status> {
        match self.rng.below(10) {
            0..=4 => self.put(step).await,
            5 => self.delete().await,
            6 | 7 => self.get().await,
            8 => self.list().await,
            _ => self.stats().await,
        }
    }

    async fn create(&mut self, step: u64) -> Result<u64, Status> {
        let name = format!("r{}c{}n{step}", self.round.number, self.me);
        let known = |known| {
            let mut model = self.round.model.lock().unwrap();
            model.names.insert(name.clone(), known);
        };
        known(Known::InDoubt);
        let created = self.client.create_collection(versioned(&name)).await?;
        known(Known::Present);
        self.mine.push(name);
        Ok(created.into_inner().manifest_seq)
    }

    async fn drop_one(&mut self) -> Result<u64, Status> {
        let at = usize::try_from(self.rng.below(self.mine.len() as u64)).unwrap();
        let name = self.mine.swap_remove(at);
        let known = |known| {
            let mut model = self.round.model.lock().unwrap();
            model.names.insert(name.clone(), known);
        };
        known(Known::InDoubt);
        let dropped = self.client.drop_collection(dropping(&name)).await?;
        known(Known::Absent);
        Ok(dropped.into_inner().manifest_seq)
    }

    async fn list(&mut self) -> Result<u64, Status> {
        let listed = self.client.list_collections(listing(self.last)).await?;
        let listed = listed.into_inner();
        let context = &self.round.context;
        assert_sorted_and_unique(&listed.names, context);
        for name in &self.mine {
            assert!(
                listed.names.contains(name),
                "{context}: {name:?} was created and is not listed: {:?}",
                listed.names
            );
        }
        Ok(listed.manifest_seq)
    }

    async fn stats(&mut self) -> Result<u64, Status> {
        let stats = self.client.stats(proto::StatsRequest {}).await?;
        Ok(stats.into_inner().manifest_seq)
    }

    async fn commit(&mut self) -> Result<u64, Status> {
        let committed = self.client.commit(proto::CommitRequest {}).await?;
        Ok(committed.into_inner().manifest_seq)
    }

    /// The collections of its own that this client puts documents in.
    fn own(&self) -> &[String] {
        if self.round.spread { &self.mine } else { &[] }
    }

    /// One of the collections this client puts documents in: the round's, and the ones it created and did not
    /// drop. The caller has one.
    fn a_collection(&mut self) -> String {
        let homes = &self.round.homes;
        let count = homes.len() + self.own().len();
        let at = usize::try_from(self.rng.below(count as u64)).unwrap();
        let mine = at
            .checked_sub(homes.len())
            .and_then(|at| self.own().get(at));
        homes.get(at).or(mine).unwrap().clone()
    }

    /// A `Put` stream of one to three messages, each of one to three documents with ids that differ, for a
    /// collection drawn for each message. Every document has a version of its own: the round, the step and its
    /// position in the stream.
    async fn put(&mut self, step: u64) -> Result<u64, Status> {
        let mut messages = Vec::new();
        let mut documents = Vec::new();
        for _ in 0..=self.rng.below(3) {
            let collection = self.a_collection();
            let first = self.rng.below(IDS);
            let texts = (0..=self.rng.below(3)).map(|n| {
                let id = format!("c{}d{}", self.me, (first + n) % IDS);
                let version =
                    (self.round.number + 1) * 1_000_000_000 + step * 1_000 + documents.len() as u64;
                let text = at_version(&id, version);
                documents.push(((collection.clone(), id), version));
                text
            });
            messages.push(putting(&collection, texts.collect()));
        }
        let sending = Doubt::Stream(documents);
        self.round.model.lock().unwrap().sending(self.me, sending);
        let put = self.client.put(support::sent(messages)).await?;
        self.round.model.lock().unwrap().answered(self.me);
        Ok(put.into_inner().manifest_seq)
    }

    /// A `Delete` of a document of its own whose stream was answered, in a collection it puts documents in; a
    /// `Get` when it has none there.
    async fn delete(&mut self) -> Result<u64, Status> {
        let ids = format!("c{}d", self.me);
        let held: Vec<Place> = {
            let model = self.round.model.lock().unwrap();
            let is_mine = |(collection, id): &Place| {
                id.starts_with(&ids)
                    && (self.round.homes.contains(collection) || self.own().contains(collection))
            };
            let held = model.documents.iter();
            held.filter(|(place, version)| version.is_some() && is_mine(place))
                .map(|(place, _)| place.clone())
                .collect()
        };
        if held.is_empty() {
            return self.get().await;
        }
        let at = usize::try_from(self.rng.below(held.len() as u64)).unwrap();
        let place = held.get(at).unwrap().clone();
        let request = deleting(&place.0, &place.1);
        let sending = Doubt::Delete(place);
        self.round.model.lock().unwrap().sending(self.me, sending);
        let deleted = self.client.delete(request).await?;
        self.round.model.lock().unwrap().answered(self.me);
        Ok(deleted.into_inner().manifest_seq)
    }

    /// A `Get` of an id of its own, at the newest seq this client was given: the text of the last answered stream
    /// that held it, and no document if none did or if its `Delete` was answered since. Every write of this id was
    /// this client's, and each was answered before this call was sent.
    async fn get(&mut self) -> Result<u64, Status> {
        let collection = self.a_collection();
        let id = format!("c{}d{}", self.me, self.rng.below(IDS));
        let place = (collection, id);
        let left = self.round.model.lock().unwrap().text(&place);
        let mut request = getting(&place.0, &place.1);
        request.min_seq = self.last;
        let got = self.client.get(request).await?.into_inner();
        let context = &self.round.context;
        assert_eq!(
            got.document_json, left,
            "{context}: Get of {place:?} is not what the answered calls left"
        );
        self.round.model.lock().unwrap().tally.gets += 1;
        Ok(got.manifest_seq)
    }
}

/// One client of a round, on a connection of its own.
async fn client(addr: SocketAddr, rng: Rng, me: u64, round: Arc<Round>) {
    // The kill may come before the connection.
    let Ok(client) = connect(addr).await else {
        return;
    };
    let caller = Caller {
        client,
        rng,
        me,
        round,
        mine: Vec::new(),
        last: 0,
    };
    caller.run().await;
}

/// The call that found the server gone. No call of this scenario is one the service refuses, so a status the
/// service made is a failure.
fn gone(status: &Status, context: &str) {
    assert!(
        !answered(status),
        "{context}: the service refused a call: {status:?}"
    );
}

/// What a server that just started holds, read through one connection that is closed again: its listing and its
/// seq, compared with the model, and then every document of the model, which settles the writes in doubt. Returns
/// the listing and the seq.
fn recovered(server: &Server, model: &Mutex<Model>, context: &str) -> (Vec<String>, u64) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let listed = runtime
        .within(LIMIT, client.list_collections(listing(0)))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner();
    let stats = runtime
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner();
    // Not equal by rule: a background compaction commits with no call (the seq "grows also with no write of yours").
    assert!(
        stats.manifest_seq >= listed.manifest_seq,
        "{context}: {} after {}",
        stats.manifest_seq,
        listed.manifest_seq
    );
    let mut model = model.lock().unwrap();
    model.check(&listed.names, listed.manifest_seq, context);
    // Every `Get` at once, on the one connection: a long loop holds thousands of documents by its last rounds.
    let reads: Vec<_> = model
        .places(&listed.names)
        .into_iter()
        .map(|place| {
            let mut client = client.clone();
            let request = getting(&place.0, &place.1);
            (
                place,
                runtime.spawn(async move { client.get(request).await }),
            )
        })
        .collect();
    let found = reads
        .into_iter()
        .map(|(place, read)| {
            let read = runtime
                .within(LIMIT, read)
                .unwrap()
                .unwrap_or_else(|status| panic!("{context}: Get of {place:?}: {status:?}"));
            (place, read.into_inner().document_json)
        })
        .collect();
    model.settle(&found, context);
    (listed.names, listed.manifest_seq)
}

/// The collections this round's clients put documents in, drawn from the ones earlier rounds left: one that holds
/// documents already, so that streams and deletes meet the documents of earlier rounds, and one more, of all the
/// collections while fewer than [`HOLDING`] hold documents, which is also when the clients spread documents over
/// the collections they create (the second value).
///
/// A round with no committing call needs one, so when the server lists no collection, one is created here, with a
/// create that is answered before the round's clients start: it is before the round's puts, and so no commit
/// after them.
fn homes(server: &Server, round: &Round, names: &[String], rng: &mut Rng) -> (Vec<String>, bool) {
    let mut model = round.model.lock().unwrap();
    if names.is_empty() {
        if !round.quiet {
            return (Vec::new(), true);
        }
        let name = format!("r{}home", round.number);
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let created = runtime
            .within(LIMIT, client.create_collection(versioned(&name)))
            .unwrap_or_else(|status| panic!("{}: {status:?}", round.context))
            .into_inner();
        model.names.insert(name.clone(), Known::Present);
        model.seen(created.manifest_seq);
        return (vec![name], true);
    }
    let mut holding: Vec<&String> = model.documents.keys().map(|(name, _)| name).collect();
    holding.dedup();
    let spread = holding.len() < HOLDING;
    let mut draw = |from: &[&String]| {
        let at = usize::try_from(rng.below(from.len().max(1) as u64)).unwrap();
        from.get(at).map(|name| (*name).clone())
    };
    let all: Vec<&String> = names.iter().collect();
    let first = draw(&holding);
    let second = draw(if spread { &all } else { &holding });
    let mut homes: Vec<String> = first.into_iter().chain(second).collect();
    homes.dedup();
    (homes, spread)
}

/// What the loop did, for its report.
#[derive(Debug, Default)]
struct Report {
    answered_calls: usize,
    killed_while_starting: u64,
    /// The rounds with no committing call, and those of them in which no response named a newer commit than the
    /// round's first listing: a count for the report, since a background commit is no failure.
    without_a_commit: (u64, u64),
    /// The `Put` streams answered in the rounds with no committing call: what a kill keeps of them, it keeps with no
    /// commit after it.
    streams_without_a_commit: usize,
}

/// One round with clients: a server over what the last kill left, compared with the model; four clients; and the
/// kill, after a drawn number of answers and a drawn delay, with calls in flight.
fn round_with_clients(
    runtime: &tokio::runtime::Runtime,
    path: &Path,
    round: Round,
    rng: &mut Rng,
    report: &mut Report,
) {
    let (seed, context) = (seed(), round.context.clone());
    let server = Server::start(path, &context);
    let (names, _) = recovered(&server, &round.model, &context);
    let (homes, spread) = homes(&server, &round, &names, rng);
    let round = Arc::new(Round {
        homes,
        spread,
        ..round
    });
    // The newest commit any answer named before the round's clients start, and the streams answered by then.
    let (before, streams_before) = {
        let model = round.model.lock().unwrap();
        (model.newest, model.tally.streams)
    };
    let streams = || round.model.lock().unwrap().tally.streams - streams_before;
    let clients: Vec<_> = (0..4_u64)
        .map(|me| {
            let rng = Rng::new(seed, (round.number << 8) | (me + 1));
            runtime.spawn(client(server.addr, rng, me, Arc::clone(&round)))
        })
        .collect();

    let target = usize::try_from(rng.below(40)).unwrap();
    let delay = Duration::from_micros(rng.below(3_000));
    let wanted = usize::from(round.shows_a_stream);
    let started = Instant::now();
    while round.answers.load(Ordering::SeqCst) < target || streams() < wanted {
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the clients did not get the answers the kill waits for"
        );
        std::thread::sleep(Duration::from_micros(200));
    }
    std::thread::sleep(delay);
    server.kill();
    for client in clients {
        runtime
            .block_on(async { tokio::time::timeout(LIMIT, client).await })
            .unwrap_or_else(|_| panic!("{context}: a client did not see the server go"))
            .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
    }
    report.answered_calls += round.answers.load(Ordering::SeqCst);
    if round.quiet {
        let newest = round.model.lock().unwrap().newest;
        report.without_a_commit.0 += 1;
        report.without_a_commit.1 += u64::from(newest == before);
        report.streams_without_a_commit += streams();
    }
    verify(path, &context);
}

#[test]
fn a_killed_server_loses_nothing_it_answered() {
    // The long loop is `PERSIA_SYSTEM_CRASH_ROUNDS=<n>`; the suite's own stays short.
    let rounds = count(
        "PERSIA_SYSTEM_CRASH_ROUNDS",
        if cfg!(feature = "slow") { 60 } else { 8 },
    );
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = clients_runtime();
    let model = Arc::new(Mutex::new(Model::default()));
    let mut report = Report::default();

    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let mut rng = Rng::new(seed, round);

        // The second round and one in five of those after the third kill the server while it starts: during the
        // open, its recovery of what the last kill left, or just after (nothing says which; the delay is drawn).
        // Nothing was answered, so the model does not move. The second round is one whatever the seed draws, so
        // the short loop has one too.
        if round == 1 || (round > 2 && rng.below(5) == 0) {
            report.killed_while_starting += 1;
            let (mut starting, _listening) = Process::spawn(command(&path));
            std::thread::sleep(Duration::from_micros(rng.below(10_000)));
            starting.kill();
            verify(&path, &context);
            continue;
        }

        // The third round sends no call that commits, whatever the seed draws, so the short loop has such a round
        // too, and it comes after a kill during a start; of the later rounds, the ones a drawn bit marks.
        let quiet = round == 2 || (round > 2 && rng.below(2) == 0);
        let round = Round {
            number: round,
            quiet,
            shows_a_stream: round == 2,
            homes: Vec::new(),
            spread: false,
            model: Arc::clone(&model),
            answers: Arc::new(AtomicUsize::new(0)),
            context,
        };
        round_with_clients(&runtime, &path, round, &mut rng, &mut report);
    }

    // What the last kill left: served again, stopped cleanly, and opened by the embedded API as a writer.
    let context = format!("seed {seed}, after {rounds} rounds");
    let server = Server::start(&path, &context);
    let (names, seq) = recovered(&server, &model, &context);
    server.stop_cleanly(&context);
    verify(&path, &context);
    let db = Db::open(&path).unwrap();
    assert_eq!(db.collection_names().unwrap(), names, "{context}");
    assert!(db.committed_seq().unwrap() >= seq, "{context}");
    let model = model.lock().unwrap();
    for place in model.documents.keys() {
        let collection = db.collection(&place.0).unwrap();
        let read = collection.get_json(&place.1).unwrap();
        assert_eq!(read, model.text(place), "{context}: {place:?} in the file");
    }
    db.close().unwrap();
    // The binary's clause of 13.0.5's [T], "with no `Commit` after it", is shown by a stream answered in a round with
    // no committing call, and the third round waits for one: a loop that reaches it never passes without one.
    assert!(
        rounds < 3 || report.streams_without_a_commit > 0,
        "{context}: no Put stream was answered in a round with no committing call"
    );
    println!(
        "crash loop: seed {seed}, {rounds} rounds ({} killed while starting; {} with no committing call, {} of \
         them with no newer commit in any answer, {} Put streams answered in them), {} answered calls, {} names, \
         {} present, manifest_seq {seq}; {}",
        report.killed_while_starting,
        report.without_a_commit.0,
        report.without_a_commit.1,
        report.streams_without_a_commit,
        report.answered_calls,
        model.names.len(),
        names.len(),
        model.report(),
    );
}
