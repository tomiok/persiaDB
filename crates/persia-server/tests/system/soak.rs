//! Many clients at once (SPEC §12.2 "Sequence numbers", "Errors", "Request ids"; ROADMAP 13.0.5, 13.0.18), each on
//! a connection of its own, against the binary.

use super::*;

const CLIENTS: u64 = 8;
/// The names every client creates and drops: where creates and drops of one name race.
const SHARED: u64 = 5;
/// The collection every client puts documents in, under ids of its own; nobody drops it.
const DOCUMENTS: &str = "docs";
/// How many ids each client puts: few, so that a stream often replaces a document, and a `Get` often finds one.
const IDS: u64 = 6;

/// What one client saw.
#[derive(Debug, Default)]
struct Seen {
    /// The request id of every response.
    ids: Vec<String>,
    /// For each shared name, the creates that made it less the drops that removed it.
    shared: BTreeMap<String, i64>,
    /// The names of its own that it created and did not drop.
    own: BTreeSet<String>,
    /// The documents of its own, each with the version its last answered `Put` stream held; none once its `Delete`
    /// was answered.
    documents: BTreeMap<String, Option<u64>>,
    /// How long each call took.
    latencies: Vec<Duration>,
    /// How long each document call took: reported, like the others, and not asserted.
    document_latencies: Vec<Duration>,
}

impl Seen {
    /// The seq of an answer, whose request id is kept: every response of the service has one.
    fn answer<T>(&mut self, answer: &tonic::Response<T>, seq: u64, context: &str) -> u64 {
        self.ids.push(generated_id(answer.metadata(), context));
        seq
    }

    /// The embedded code's name of a failure the service made, whose request id is kept: both are always there,
    /// and the message is bounded.
    fn refusal(&mut self, status: &Status, context: &str) -> String {
        self.ids.push(generated_id(status.metadata(), context));
        assert!(status.message().len() <= 1024, "{context}: {status:?}");
        error_code(status)
            .unwrap_or_else(|| panic!("{context}: no persia-error-code: {status:?}"))
            .to_owned()
    }
}

/// The response's id, which the server made: no client here sends one.
fn generated_id(metadata: &MetadataMap, context: &str) -> String {
    let id =
        request_id(metadata).unwrap_or_else(|| panic!("{context}: no request id: {metadata:?}"));
    assert!(is_generated(&id), "{context}: {id:?}");
    id
}

/// A seq a call returned: no smaller than `floor`, the largest seq of the calls, of any client, that had
/// returned when this call was sent. Then it is one of those itself.
fn returned(seq: u64, floor: u64, newest: &AtomicU64, context: &str) {
    assert!(
        seq >= floor,
        "{context}: manifest_seq went back from {floor} to {seq}"
    );
    newest.fetch_max(seq, Ordering::SeqCst);
}

/// One client of the churn. Each call returns the seq of its answer, or nothing when the service refused it in
/// a way the race allows.
struct Churner {
    client: Client,
    /// A second connection of this client's: a document that a `Put` on the first one answered is read on either.
    other: Client,
    me: u64,
    seen: Seen,
    /// The newest seq this client was given.
    last: u64,
}

impl Churner {
    /// A create of a name every client creates and drops.
    async fn create_shared(&mut self, name: String, context: &str) -> Option<u64> {
        match self.client.create_collection(named(&name)).await {
            Ok(created) => {
                *self.seen.shared.entry(name).or_default() += 1;
                let seq = created.get_ref().manifest_seq;
                Some(self.seen.answer(&created, seq, context))
            }
            Err(status) => {
                // The one refusal the race allows. A create answers with the schema its own call stored (ROADMAP
                // 13.0.23), so another client's drop of the name never makes it `NOT_FOUND`.
                let code = self.seen.refusal(&status, context);
                assert_eq!(
                    (status.code(), code.as_str()),
                    (Code::AlreadyExists, "PERSIA_ALREADY_EXISTS"),
                    "{context}: create: {status:?}"
                );
                None
            }
        }
    }

    async fn drop_shared(&mut self, name: String, context: &str) -> Option<u64> {
        match self.client.drop_collection(dropping(&name)).await {
            Ok(dropped) => {
                *self.seen.shared.entry(name).or_default() -= 1;
                let seq = dropped.get_ref().manifest_seq;
                Some(self.seen.answer(&dropped, seq, context))
            }
            Err(status) => {
                let code = self.seen.refusal(&status, context);
                assert_eq!(
                    (status.code(), code.as_str()),
                    (Code::NotFound, "PERSIA_NOT_FOUND"),
                    "{context}: drop: {status:?}"
                );
                None
            }
        }
    }

    /// A create of a name no other client uses: it succeeds.
    async fn create_own(&mut self, step: u64, context: &str) -> Option<u64> {
        let name = format!("own{}-{step}", self.me);
        let created = self
            .client
            .create_collection(named(&name))
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        self.seen.own.insert(name);
        let seq = created.get_ref().manifest_seq;
        Some(self.seen.answer(&created, seq, context))
    }

    /// A drop of one of its own names, when it has one: it succeeds.
    async fn drop_own(&mut self, context: &str) -> Option<u64> {
        let name = self.seen.own.pop_first()?;
        let dropped = self
            .client
            .drop_collection(dropping(&name))
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        let seq = dropped.get_ref().manifest_seq;
        Some(self.seen.answer(&dropped, seq, context))
    }

    /// A listing at the newest seq this client was given: this node is never behind it, the names are in order,
    /// and every name of its own is among them.
    async fn list(&mut self, context: &str) -> Option<u64> {
        let min_seq = self.last;
        let listed = self
            .client
            .list_collections(listing(min_seq))
            .await
            .unwrap_or_else(|status| panic!("{context}: min_seq {min_seq}: {status:?}"));
        let names = &listed.get_ref().names;
        assert_sorted_and_unique(names, context);
        for name in &self.seen.own {
            assert!(
                names.contains(name),
                "{context}: {name:?} is not in {names:?}"
            );
        }
        let seq = listed.get_ref().manifest_seq;
        Some(self.seen.answer(&listed, seq, context))
    }

    async fn commit(&mut self, context: &str) -> Option<u64> {
        let committed = self
            .client
            .commit(proto::CommitRequest {})
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        let seq = committed.get_ref().manifest_seq;
        Some(self.seen.answer(&committed, seq, context))
    }

    /// A `Put` stream of one to three messages, each of one or two documents under ids of this client's own that
    /// differ, with a version of its own for each document: the step and its position in the stream. It succeeds:
    /// nobody drops the collection.
    async fn put(&mut self, step: u64, rng: &mut Rng, context: &str) -> Option<u64> {
        let mut held = Vec::new();
        let mut messages = Vec::new();
        for _ in 0..=rng.below(3) {
            let first = rng.below(IDS);
            let texts = (0..=rng.below(2)).map(|n| {
                let id = format!("c{}d{}", self.me, (first + n) % IDS);
                let version = step * 100 + held.len() as u64;
                let text = at_version(&id, version);
                held.push((id, version));
                text
            });
            messages.push(putting(DOCUMENTS, texts.collect()));
        }
        let put = self
            .client
            .put(support::sent(messages))
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        for (id, version) in held {
            self.seen.documents.insert(id, Some(version));
        }
        let seq = put.get_ref().manifest_seq;
        Some(self.seen.answer(&put, seq, context))
    }

    /// A `Delete` of the id `number` of this client's own, on its first connection. It succeeds whether or not the
    /// id has a document (SPEC §12.2).
    async fn delete(&mut self, number: u64, context: &str) -> Option<u64> {
        let id = format!("c{}d{number}", self.me);
        let deleted = self
            .client
            .delete(deleting(DOCUMENTS, &id))
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        self.seen.documents.insert(id, None);
        let seq = deleted.get_ref().manifest_seq;
        Some(self.seen.answer(&deleted, seq, context))
    }

    /// A `Get` of the id `number` of this client's own, at the newest seq this client was given, on its first
    /// connection or on its second: the text of the last answered `Put` stream that held the id, on any connection
    /// (SPEC §12.2: every read on this node sees it), and no document if none did or if its `Delete` was answered
    /// since. Every write of the id was this client's, and each was answered before this call was sent.
    async fn get(&mut self, number: u64, on_the_second: bool, context: &str) -> Option<u64> {
        let id = format!("c{}d{number}", self.me);
        let version = self.seen.documents.get(&id).copied().flatten();
        let mut request = getting(DOCUMENTS, &id);
        request.min_seq = self.last;
        let client = if on_the_second {
            &mut self.other
        } else {
            &mut self.client
        };
        let got = client
            .get(request)
            .await
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        assert_eq!(
            got.get_ref().document_json,
            version.map(|version| at_version(&id, version)),
            "{context}: Get of {id:?} on the client's {} connection is not what its answered calls left",
            if on_the_second { "second" } else { "first" }
        );
        let seq = got.get_ref().manifest_seq;
        Some(self.seen.answer(&got, seq, context))
    }
}

/// How much one client does: `steps` calls, and none begun after `until`. A disk that is slow for a while (the
/// writes of another process hold every `fsync` of the machine) makes the soak shorter, never a failure: what
/// fails it is a call that does not return.
#[derive(Clone, Copy)]
struct Budget {
    steps: u64,
    until: Instant,
}

/// One client's calls, drawn from `rng`.
async fn churn(
    addr: SocketAddr,
    mut rng: Rng,
    me: u64,
    budget: Budget,
    newest: Arc<AtomicU64>,
    doing: Arc<Mutex<Vec<String>>>,
    context: String,
) -> Seen {
    let mut churner = Churner {
        client: connect(addr).await.unwrap(),
        other: connect(addr).await.unwrap(),
        me,
        seen: Seen::default(),
        last: 0,
    };
    let steps = budget.steps;
    for step in 0..steps {
        if Instant::now() >= budget.until {
            break;
        }
        let context = format!("{context}, client {me}, step {step}");
        let floor = newest.load(Ordering::SeqCst);
        let sent = Instant::now();
        let shared = format!("shared{}", rng.below(SHARED));
        let call = rng.below(14);
        // For the report of a soak that does not end: the call this client is waiting for.
        if let Some(doing) = doing.lock().unwrap().get_mut(usize::try_from(me).unwrap()) {
            *doing = format!("step {step} of {steps}, call {call} ({shared})");
        }
        let seq = match call {
            0 | 1 => churner.create_shared(shared, &context).await,
            2 | 3 => churner.drop_shared(shared, &context).await,
            4 | 5 => churner.create_own(step, &context).await,
            6 => churner.drop_own(&context).await,
            7 => churner.list(&context).await,
            8 => churner.commit(&context).await,
            9 | 10 => churner.put(step, &mut rng, &context).await,
            11 => churner.delete(rng.below(IDS), &context).await,
            _ => {
                let (number, on_the_second) = (rng.below(IDS), rng.below(2) == 1);
                churner.get(number, on_the_second, &context).await
            }
        };
        churner.seen.latencies.push(sent.elapsed());
        if call > 8 {
            churner.seen.document_latencies.push(sent.elapsed());
        }
        if let Some(seq) = seq {
            returned(seq, floor, &newest, &context);
            let last = churner.last;
            assert!(
                seq >= last,
                "{context}: manifest_seq went back from {last} to {seq} for one client"
            );
            churner.last = seq;
        }
    }
    if let Some(doing) = doing.lock().unwrap().get_mut(usize::try_from(me).unwrap()) {
        "done".clone_into(doing);
    }
    churner.seen
}

/// One create of `name` on each connection, all at once: exactly one makes the collection, and the others are
/// told it exists. Returns every response's request id.
async fn collide(
    clients: &[Client],
    name: &str,
    newest: &Arc<AtomicU64>,
    context: &str,
) -> Vec<String> {
    let floor = newest.load(Ordering::SeqCst);
    let mut calls = tokio::task::JoinSet::new();
    for client in clients {
        let mut client = client.clone();
        let request = named(name);
        calls.spawn(async move { client.create_collection(request).await });
    }
    let mut made = 0;
    let mut seen = Seen::default();
    while let Some(call) = calls.join_next().await {
        match call.unwrap() {
            Ok(created) => {
                made += 1;
                let seq = created.get_ref().manifest_seq;
                returned(seen.answer(&created, seq, context), floor, newest, context);
            }
            Err(status) => {
                let code = seen.refusal(&status, context);
                assert_eq!(
                    (status.code(), code.as_str()),
                    (Code::AlreadyExists, "PERSIA_ALREADY_EXISTS"),
                    "{context}: {status:?}"
                );
            }
        }
    }
    assert_eq!(
        made,
        1,
        "{context}: exactly one of {} creates succeeds",
        clients.len()
    );
    seen.ids
}

/// Read-only embedded opens of the served file (they do not take the writer lock, SPEC §4.5.1; each holds a reader
/// lease, §9.3) until `done`: each finds a whole
/// commit, no older than the one before. Returns how many there were.
fn read_beside(
    path: &Path,
    done: impl Fn() -> bool,
    bound: Duration,
    stuck: impl Fn() -> String,
) -> u64 {
    let context = "a read-only open beside the server";
    let started = Instant::now();
    let (mut opens, mut newest) = (0, 0);
    while !done() {
        assert!(
            started.elapsed() < bound,
            "the clients did not finish: {}",
            stuck()
        );
        let reader = OpenOptions::new()
            .read_only(true)
            .open(path)
            .unwrap_or_else(|err| panic!("{context}: {err}: {}", stuck()));
        let seq = reader.committed_seq().unwrap();
        assert!(
            seq >= newest,
            "{context}: a reader went back from {newest} to {seq}: {}",
            stuck()
        );
        newest = seq;
        assert_sorted_and_unique(&reader.collection_names().unwrap(), context);
        opens += 1;
    }
    opens
}

/// What the clients saw, together.
#[derive(Debug, Default)]
struct Total {
    ids: Vec<String>,
    /// The names the database must hold at the end.
    expected: BTreeSet<String>,
    /// The documents the collection of documents must hold at the end, each with its version; none for an id whose
    /// `Delete` was answered last. Each client has ids of its own.
    documents: BTreeMap<String, Option<u64>>,
    latencies: Vec<Duration>,
    document_latencies: Vec<Duration>,
}

impl Total {
    /// Adds what each client saw. A shared name is there exactly when one more create made it than drops
    /// removed it; a name of a client's own, when that client did not drop it.
    fn add(&mut self, clients: Vec<Seen>, context: &str) {
        let mut shared: BTreeMap<String, i64> = BTreeMap::new();
        for client in clients {
            for (name, net) in client.shared {
                *shared.entry(name).or_default() += net;
            }
            self.expected.extend(client.own);
            self.documents.extend(client.documents);
            self.ids.extend(client.ids);
            self.latencies.extend(client.latencies);
            self.document_latencies.extend(client.document_latencies);
        }
        for (name, net) in shared {
            assert!(
                net == 0 || net == 1,
                "{context}: {name:?}: creates less drops is {net}"
            );
            if net == 1 {
                self.expected.insert(name);
            }
        }
    }

    /// No two calls share a request id. Returns how many responses there were.
    fn assert_ids_are_unique(&mut self, context: &str) -> usize {
        let responses = self.ids.len();
        self.ids.sort_unstable();
        self.ids.dedup();
        assert_eq!(
            self.ids.len(),
            responses,
            "{context}: a request id was used twice"
        );
        responses
    }

    /// The file after the stop holds every client's documents as its answered calls left them. Returns how many
    /// documents that is.
    fn assert_documents_are_kept(&self, db: &Db, context: &str) -> usize {
        let collection = db.collection(DOCUMENTS).unwrap();
        for (id, version) in &self.documents {
            assert_eq!(
                collection.get_json(id).unwrap(),
                version.map(|version| at_version(id, version)),
                "{context}: {id:?} in the file is not what the answered calls left"
            );
        }
        self.documents.values().flatten().count()
    }

    /// The latency below which `percent` of the calls ended.
    fn latency(&mut self, percent: usize) -> Duration {
        percentile(&mut self.latencies, percent)
    }
}

/// The latency below which `percent` of `latencies` are.
fn percentile(latencies: &mut [Duration], percent: usize) -> Duration {
    latencies.sort_unstable();
    let at = latencies.len().saturating_sub(1) * percent / 100;
    latencies.get(at).copied().unwrap_or_default()
}

/// Before the churn: the collection of the documents, which nobody drops, and creates of one name at once, six
/// times. Adds the names they leave to `total`.
fn collisions(
    runtime: &tokio::runtime::Runtime,
    addr: SocketAddr,
    newest: &Arc<AtomicU64>,
    total: &mut Total,
    context: &str,
) {
    let hot: Vec<String> = (0..6).map(|n| format!("hot{n}")).collect();
    runtime.block_on(async {
        let mut clients = Vec::new();
        for _ in 0..CLIENTS {
            clients.push(connect(addr).await.unwrap());
        }
        let mut first = connect(addr).await.unwrap();
        let created = first.create_collection(versioned(DOCUMENTS));
        let created = tokio::time::timeout(LIMIT, created).await.unwrap();
        let created = created.unwrap_or_else(|status| panic!("{context}: {status:?}"));
        newest.fetch_max(created.get_ref().manifest_seq, Ordering::SeqCst);
        for name in &hot {
            let context = format!("{context}, {name}");
            let colliding = collide(&clients, name, newest, &context);
            let ids = tokio::time::timeout(LIMIT, colliding).await.unwrap();
            total.ids.extend(ids);
        }
    });
    total.expected.extend(hot);
    total.expected.insert(DOCUMENTS.to_owned());
}

#[test]
fn many_clients_at_once_see_one_consistent_database() {
    // The long soak is `PERSIA_SYSTEM_SOAK_STEPS=<n>` (calls of each client); the suite's own stays short.
    let default = if cfg!(feature = "slow") { 300 } else { 40 };
    let steps = count("PERSIA_SYSTEM_SOAK_STEPS", default);
    let seed = seed();
    let context = format!("seed {seed}");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let server = Server::start(&path, &context);
    let addr = server.addr;
    let runtime = clients_runtime();
    let newest = Arc::new(AtomicU64::new(0));
    let mut total = Total::default();
    collisions(&runtime, addr, &newest, &mut total, &context);

    // Every client at once: creates and drops of shared names, of names of its own, listings and commits, and
    // `Put` streams, deletes and reads of documents under ids of its own.
    let doing = Arc::new(Mutex::new(vec![
        String::new();
        usize::try_from(CLIENTS).unwrap()
    ]));
    // The time grows with the soak: a long one makes thousands of collections, and each commit writes them all.
    let started = Instant::now();
    let time = Duration::from_millis(100) * u32::try_from(steps).unwrap();
    let budget = Budget {
        steps,
        until: started + time,
    };
    let churning: Vec<_> = (0..CLIENTS)
        .map(|me| {
            let rng = Rng::new(seed, 0x50AC_0000 | me);
            let (newest, doing) = (Arc::clone(&newest), Arc::clone(&doing));
            runtime.spawn(churn(addr, rng, me, budget, newest, doing, context.clone()))
        })
        .collect();
    // A call begun within the time has `LIMIT` to return.
    let bound = time + LIMIT;
    let done = || churning.iter().all(tokio::task::JoinHandle::is_finished);
    // What a soak that does not end was doing: each client's call, and the server's log.
    let stuck = || format!("{context}: {:?}\n{}", doing.lock().unwrap(), server.log());
    let opens = read_beside(&path, done, bound, stuck);
    let took = started.elapsed();
    let clients = churning
        .into_iter()
        .map(|client| {
            runtime
                .block_on(async { tokio::time::timeout(LIMIT, client).await })
                .unwrap_or_else(|_| panic!("{context}: a client did not finish"))
                .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"))
        })
        .collect();
    total.add(clients, &context);

    let newest = newest.load(Ordering::SeqCst);
    let listed = runtime
        .block_on(async {
            let mut client = connect(addr).await.unwrap();
            tokio::time::timeout(LIMIT, client.list_collections(listing(newest))).await
        })
        .unwrap()
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner();
    let expected: Vec<String> = total.expected.iter().cloned().collect();
    assert_eq!(listed.names, expected, "{context}");
    assert!(listed.manifest_seq >= newest, "{context}");
    let responses = total.assert_ids_are_unique(&context);

    drop(runtime);
    server.stop_cleanly(&context);
    let found = on_disk(&path);
    let names = found.collection_names().unwrap();
    assert_eq!(names, expected, "{context}");
    let documents = total.assert_documents_are_kept(&found, &context);
    println!(
        "soak: seed {seed}, {CLIENTS} clients, {} of {} calls in {took:?} (p50 {:?}, p99 {:?}, max {:?}), \
         {responses} request ids, {opens} read-only opens, {} collections; {} document calls (p50 {:?}, p99 {:?}, \
         max {:?}), {documents} documents kept",
        total.latencies.len(),
        CLIENTS * steps,
        total.latency(50),
        total.latency(99),
        total.latency(100),
        names.len(),
        total.document_latencies.len(),
        percentile(&mut total.document_latencies, 50),
        percentile(&mut total.document_latencies, 99),
        percentile(&mut total.document_latencies, 100),
    );
}
