//! The database's file, and its blob pack, moved away and back while clients write (SPEC §4.5.3, §9.3, §12.2 "Errors"
//! and "Health"; ROADMAP 13.0.26, 13.0.33): what `files` shows with one client and one call at a time, here with calls
//! in flight at each move, a clean stop, and a kill.
//!
//! The test renames the file, so it knows more than that a call got one answer or the other: a write sent after the
//! file was gone and answered before it came back must be refused, and one sent and answered while the file was in its
//! place must not be ([`Watched::judge`]). Only a write that a rename overlaps may be either, and then what the file
//! holds is what the answer said.

use super::crash::{Doubt, Known, Model, gone, recovered};
use super::*;

/// How many clients write at once.
const CLIENTS: u64 = 4;

/// How many ids of its own each client writes, in each of [`HOMES`]: few, so that a refused write is often of a
/// document that is there.
const IDS: u64 = 6;

/// The collections the documents go to.
const HOMES: [&str; 2] = ["a", "b"];

/// A file that the test moves away and back, and what the clients saw of it.
struct Watched {
    path: std::path::PathBuf,
    aside: std::path::PathBuf,
    /// Where the file is: grows by one before each rename and by one after it. So an odd number is a rename that
    /// runs, and of the even ones 0, 4, 8.. are the file in its place and 2, 6, 10.. the file away.
    place: AtomicU64,
    /// The writes of this file that were answered OK, and the ones refused because it was moved.
    written: AtomicUsize,
    refused: AtomicUsize,
    /// The clients end after the call they are in.
    done: std::sync::atomic::AtomicBool,
    /// The test kills the server, or is about to: only then may a client lose its connection.
    killed: std::sync::atomic::AtomicBool,
}

impl Watched {
    fn new(path: &Path, aside: &Path) -> Arc<Self> {
        Arc::new(Self {
            path: path.to_owned(),
            aside: aside.to_owned(),
            place: AtomicU64::new(0),
            written: AtomicUsize::new(0),
            refused: AtomicUsize::new(0),
            done: std::sync::atomic::AtomicBool::new(false),
            killed: std::sync::atomic::AtomicBool::new(false),
        })
    }

    fn rename(&self, from: &Path, to: &Path) {
        self.place.fetch_add(1, Ordering::SeqCst);
        std::fs::rename(from, to).unwrap();
        self.place.fetch_add(1, Ordering::SeqCst);
    }

    fn move_away(&self) {
        self.rename(&self.path, &self.aside);
    }

    fn move_back(&self) {
        self.rename(&self.aside, &self.path);
    }

    /// Where the file is, for [`Watched::judge`]: read before a write is sent.
    fn now(&self) -> u64 {
        self.place.load(Ordering::SeqCst)
    }

    /// Whether the file has been away since `sent`, all the time.
    fn away_since(&self, sent: u64) -> bool {
        sent % 4 == 2 && self.now() == sent
    }

    fn kill(&self, server: Server) {
        self.killed.store(true, Ordering::SeqCst);
        server.kill();
    }

    /// The end of a client whose call got no answer of the service: the kill came first.
    fn lost(&self, status: &Status, context: &str) {
        gone(status, context);
        assert!(
            self.killed.load(Ordering::SeqCst),
            "{context}: a call lost its connection to a server that runs: {status:?}"
        );
    }

    fn is_done(&self) -> bool {
        self.done.load(Ordering::SeqCst)
    }

    /// Holds the answer to a write of this file, sent at `sent`, to where the file was meanwhile, and counts it. A
    /// refusal is `ABORTED` as `PERSIA_CONFLICT`, and the service answers a write in no other way.
    fn judge(&self, sent: u64, refusal: Option<&Status>, context: &str) {
        let (away, home) = (
            self.away_since(sent),
            sent.is_multiple_of(4) && self.now() == sent,
        );
        if let Some(status) = refusal {
            resources::assert_server_side(status, Code::Aborted, "PERSIA_CONFLICT", context);
            assert!(
                !home,
                "{context}: refused with the file in its place: {status:?}"
            );
            self.refused.fetch_add(1, Ordering::SeqCst);
        } else {
            assert!(
                !away,
                "{context}: a write was acknowledged with the file away"
            );
            self.written.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Moves the file away and back `times` times, each time until up to 9 writes were refused, then until as many
    /// were answered OK. A tenth of the waits is for none, so that renames also follow one another at once.
    fn move_about(
        &self,
        server: &Server,
        clients: &[tokio::task::JoinHandle<()>],
        rng: &mut Rng,
        times: u64,
        context: &str,
    ) {
        let mut some = || usize::try_from(rng.below(10)).unwrap();
        for _ in 0..times {
            self.move_away();
            healthy_until(server, clients, &self.refused, some(), context);
            self.move_back();
            healthy_until(server, clients, &self.written, some(), context);
        }
    }

    /// A move away that at least one write meets.
    fn move_away_and_refuse(
        &self,
        server: &Server,
        clients: &[tokio::task::JoinHandle<()>],
        context: &str,
    ) {
        self.move_away();
        healthy_until(server, clients, &self.refused, 1, context);
    }
}

/// Asks both health checks, which must be 200 wherever the file is, once and then until `counter` has grown by `more`.
/// Ends early when a client did: its failure is the test's, and the caller's join reports it.
fn healthy_until(
    server: &Server,
    clients: &[tokio::task::JoinHandle<()>],
    counter: &AtomicUsize,
    more: usize,
    context: &str,
) {
    let (started, before) = (Instant::now(), counter.load(Ordering::SeqCst));
    loop {
        for check in ["/readyz", "/livez"] {
            let status = load::health(server.addr, check, context);
            assert_eq!(status, 200, "{context}: {check}: {}", server.log());
        }
        if counter.load(Ordering::SeqCst) >= before + more
            || clients.iter().any(tokio::task::JoinHandle::is_finished)
        {
            return;
        }
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the clients did not get the answers the test waits for"
        );
    }
}

/// Waits for every client: a failed assertion of one is the test's failure.
fn join(
    runtime: &tokio::runtime::Runtime,
    clients: Vec<tokio::task::JoinHandle<()>>,
    context: &str,
) {
    for client in clients {
        runtime
            .block_on(async { tokio::time::timeout(LIMIT, client).await })
            .unwrap_or_else(|_| panic!("{context}: a client did not end"))
            .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
    }
}

/// One client: writes its own ids, one call at a time, until the file's [`Watched::done`] or until the server is
/// gone.
struct Writer {
    client: Client,
    rng: Rng,
    me: u64,
    round: u64,
    file: Arc<Watched>,
    model: Arc<Mutex<Model>>,
    context: String,
}

impl Writer {
    async fn run(mut self) {
        for step in 0_u64.. {
            if self.file.is_done() {
                return;
            }
            let answer = match self.rng.below(16) {
                0..=8 => self.put(step).await,
                9 | 10 => self.delete().await,
                11 => self.commit().await,
                12 => self.create(step).await,
                _ => self.get().await,
            };
            if let Err(status) = answer {
                return self.file.lost(&status, &self.context);
            }
        }
    }

    fn a_place(&mut self) -> Place {
        let home = HOMES.get(usize::from(self.rng.below(2) == 0)).unwrap();
        (
            (*home).to_owned(),
            format!("c{}d{}", self.me, self.rng.below(IDS)),
        )
    }

    /// Sends one write of documents, in doubt until its answer, and settles it by that: put or deleted, or refused
    /// with the first `count` documents of the stream put. A write that got no answer because the server was killed
    /// was not made if the file was away since before it was sent.
    fn settle<T>(
        &self,
        sent: u64,
        answer: Result<T, Status>,
        count: impl Fn(&Status) -> usize,
    ) -> Result<(), Status> {
        let mut model = self.model.lock().unwrap();
        match answer {
            Ok(_) => {
                self.file.judge(sent, None, &self.context);
                model.answered(self.me);
            }
            Err(status) if answered(&status) => {
                self.file.judge(sent, Some(&status), &self.context);
                let count = count(&status);
                assert!(
                    count == 0 || !self.file.away_since(sent),
                    "{}: {count} documents put with the file away",
                    self.context
                );
                model.refused(self.me, count);
            }
            Err(status) => {
                if self.file.away_since(sent) {
                    model.refused(self.me, 0);
                }
                return Err(status);
            }
        }
        Ok(())
    }

    /// A `Put` stream of one to three messages of one to three documents. A refusal's count is of whole messages, and
    /// never of all of them.
    async fn put(&mut self, step: u64) -> Result<(), Status> {
        let (mut messages, mut documents, mut counts) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..=self.rng.below(3) {
            counts.push(documents.len());
            let (home, _) = self.a_place();
            let first = self.rng.below(IDS);
            let texts = (0..=self.rng.below(3)).map(|n| {
                let id = format!("c{}d{}", self.me, (first + n) % IDS);
                let version =
                    (self.round + 1) * 1_000_000_000 + step * 1_000 + documents.len() as u64;
                let text = at_version(&id, version);
                documents.push(((home.clone(), id), version));
                text
            });
            messages.push(putting(&home, texts.collect()));
        }
        let sent = self.file.now();
        let doubt = Doubt::Stream(documents);
        self.model.lock().unwrap().sending(self.me, doubt);
        let answer = self.client.put(support::sent(messages)).await;
        self.settle(sent, answer, |status| {
            let count = put_count(status).unwrap().parse().unwrap();
            let context = &self.context;
            assert!(counts.contains(&count), "{context}: {counts:?}: {status:?}");
            count
        })
    }

    async fn delete(&mut self) -> Result<(), Status> {
        let place = self.a_place();
        let request = deleting(&place.0, &place.1);
        let sent = self.file.now();
        {
            // The id may never have been put: its delete succeeds.
            let mut model = self.model.lock().unwrap();
            model.sending(self.me, Doubt::Delete(place));
        }
        let answer = self.client.delete(request).await;
        self.settle(sent, answer, |_| 0)
    }

    async fn commit(&mut self) -> Result<(), Status> {
        let sent = self.file.now();
        match self.client.commit(proto::CommitRequest {}).await {
            Ok(commit) => {
                self.file.judge(sent, None, &self.context);
                let seq = commit.into_inner().manifest_seq;
                self.model.lock().unwrap().seen(seq);
            }
            Err(status) if answered(&status) => {
                self.file.judge(sent, Some(&status), &self.context);
            }
            Err(status) => return Err(status),
        }
        Ok(())
    }

    /// The create of a new name: refused, no listing may have it.
    async fn create(&mut self, step: u64) -> Result<(), Status> {
        let name = format!("r{}c{}s{step}", self.round, self.me);
        let sent = self.file.now();
        let know = |known: Known| {
            let mut model = self.model.lock().unwrap();
            model.names.insert(name.clone(), known);
        };
        know(Known::InDoubt);
        match self.client.create_collection(named(&name)).await {
            Ok(_) => {
                self.file.judge(sent, None, &self.context);
                know(Known::Present);
            }
            Err(status) if answered(&status) => {
                self.file.judge(sent, Some(&status), &self.context);
                know(Known::Absent);
            }
            Err(status) => {
                if self.file.away_since(sent) {
                    know(Known::Absent);
                }
                return Err(status);
            }
        }
        Ok(())
    }

    /// A read, which goes on wherever the file is: the document as this client's answers left it.
    async fn get(&mut self) -> Result<(), Status> {
        let place = self.a_place();
        let left = self.model.lock().unwrap().text(&place);
        let got = self.client.get(getting(&place.0, &place.1)).await?;
        let context = &self.context;
        assert_eq!(
            got.into_inner().document_json,
            left,
            "{context}: Get of {place:?} is not what the answers left"
        );
        self.model.lock().unwrap().compared();
        Ok(())
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut hex, byte| {
        write!(hex, "{byte:02x}").unwrap();
        hex
    })
}

/// Creates the collections of the documents, before any move.
fn with_homes(server: &Server, model: &Mutex<Model>, context: &str) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    for home in HOMES {
        runtime
            .within(LIMIT, client.create_collection(versioned(home)))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        let mut model = model.lock().unwrap();
        model.names.insert(home.to_owned(), Known::Present);
    }
}

fn writers(
    runtime: &tokio::runtime::Runtime,
    server: &Server,
    round: u64,
    file: &Arc<Watched>,
    model: &Arc<Mutex<Model>>,
    context: &str,
) -> Vec<tokio::task::JoinHandle<()>> {
    let addr = server.addr;
    (0..CLIENTS)
        .map(|me| {
            let rng = Rng::new(seed(), 0x3013_0026_0000 | (round << 8) | me);
            let (file, model) = (Arc::clone(file), Arc::clone(model));
            let context = context.to_owned();
            runtime.spawn(async move {
                // The kill may come before the connection.
                let Ok(client) = connect(addr).await else {
                    assert!(
                        file.killed.load(Ordering::SeqCst),
                        "{context}: no connection"
                    );
                    return;
                };
                let writer = Writer {
                    client,
                    rng,
                    me,
                    round,
                    file,
                    model,
                    context,
                };
                writer.run().await;
            })
        })
        .collect()
}

/// The file, opened by the embedded API as a writer, holds what the answers say and nothing else.
fn assert_in_the_file(path: &Path, model: &Mutex<Model>, context: &str) {
    let mut model = model.lock().unwrap();
    let db = Db::open(path).unwrap();
    let names = db.collection_names().unwrap();
    model.check(&names, db.committed_seq().unwrap(), context);
    let places = model.places(&names);
    let found: BTreeMap<Place, Option<String>> = places
        .into_iter()
        .map(|place| {
            let read = db.collection(&place.0).unwrap().get_json(&place.1).unwrap();
            (place, read)
        })
        .collect();
    model.settle(&found, context);
    db.close().unwrap();
}

/// The file is moved away and back 8 times under four clients that put (streams of up to three messages), delete,
/// commit, create and read. A write is refused as `PERSIA_CONFLICT` when the file is away and only then, with the count
/// of the documents its stream had put; every read is answered with what the answers left; both health checks stay
/// 200. The file is back at the end, so the stop is clean, and the file has every write that was answered OK and none
/// that was refused.
#[test]
fn a_file_moved_away_and_back_under_load_keeps_what_was_answered_and_nothing_refused() {
    let seed = seed();
    let context = format!("seed {seed}, moves under load");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let file = Watched::new(&path, &dir.path().join("aside"));
    let model = Arc::new(Mutex::new(Model::default()));
    let runtime = clients_runtime();
    let server = Server::start(&path, &context);
    with_homes(&server, &model, &context);

    let clients = writers(&runtime, &server, 0, &file, &model, &context);
    let mut rng = Rng::new(seed, 0x3013_0026);
    healthy_until(&server, &clients, &file.written, 5, &context);
    file.move_about(&server, &clients, &mut rng, 8, &context);
    file.move_away_and_refuse(&server, &clients, &context);
    file.move_back();
    healthy_until(&server, &clients, &file.written, 5, &context);
    file.done.store(true, Ordering::SeqCst);
    join(&runtime, clients, &context);

    server.stop_cleanly(&context);
    verify(&path, &context);
    assert_in_the_file(&path, &model, &context);
    println!(
        "moved: {context}: {} writes answered OK, {} refused; {}",
        file.written.load(Ordering::SeqCst),
        file.refused.load(Ordering::SeqCst),
        model.lock().unwrap().report()
    );
}

/// When a round of the kill scenario kills the server.
#[derive(Debug, Clone, Copy)]
enum Kill {
    /// As soon as the file is back.
    Back,
    /// With the file away and writes refused.
    Away,
    /// As soon as the file is away, with writes in flight that passed their check before.
    Leaving,
}

/// The same with `kill -9`, round after round on one file: right after a move back, while the file is away, or right
/// after a move away. The operator then puts the file back, and the next server has every write that was answered OK,
/// none that was refused, none sent while the file was away, and of the ones in flight what a kill may leave.
#[test]
fn a_server_killed_around_a_move_of_its_file_loses_nothing_answered_and_adds_nothing_refused() {
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let model = Arc::new(Mutex::new(Model::default()));
    let runtime = clients_runtime();
    let (mut written, mut refused) = (0, 0);
    let rounds = [Kill::Back, Kill::Away, Kill::Leaving]
        .into_iter()
        .cycle()
        .take(if cfg!(feature = "slow") { 60 } else { 9 });
    for (round, kill) in (0_u64..).zip(rounds) {
        let context = format!("seed {seed}, round {round}, killed {kill:?}");
        let mut rng = Rng::new(seed, 0x3013_1000 | round);
        let server = Server::start(&path, &context);
        if round == 0 {
            with_homes(&server, &model, &context);
        }
        recovered(&server, &model, &context);
        let file = Watched::new(&path, &dir.path().join("aside"));
        let clients = writers(&runtime, &server, round, &file, &model, &context);
        healthy_until(&server, &clients, &file.written, 1, &context);
        let times = rng.below(3);
        file.move_about(&server, &clients, &mut rng, times, &context);
        match kill {
            Kill::Back => {
                file.move_away_and_refuse(&server, &clients, &context);
                file.move_back();
            }
            Kill::Away => file.move_away_and_refuse(&server, &clients, &context),
            Kill::Leaving => file.move_away(),
        }
        file.kill(server);
        // Before the file is put back: a client compares where it is with where it was.
        join(&runtime, clients, &context);
        if !matches!(kill, Kill::Back) {
            file.move_back();
        }
        verify(&path, &context);
        written += file.written.load(Ordering::SeqCst);
        refused += file.refused.load(Ordering::SeqCst);
    }

    let context = format!("seed {seed}, after the kills");
    let server = Server::start(&path, &context);
    recovered(&server, &model, &context);
    server.stop_cleanly(&context);
    assert_in_the_file(&path, &model, &context);
    println!(
        "moved: {context}: {written} writes answered OK, {refused} refused; {}",
        model.lock().unwrap().report()
    );
}

/// The collection of the pack scenario: its documents have no fields, and some name a blob.
const FILES: &str = "files";

/// What the answers of the pack scenario say the database holds.
#[derive(Default)]
struct Stored {
    /// The blobs of answered `PutBlob`s, with the bytes that were sent.
    held: Vec<(proto::BlobRef, Vec<u8>)>,
    /// The bytes of refused `PutBlob`s, and of ones sent and never answered while the pack was away.
    refused: Vec<Vec<u8>>,
    /// The documents of answered `Put`s, each with the place in `held` of the blob it names, if it names one.
    documents: BTreeMap<String, Option<usize>>,
    /// The refused blobs that were sent again and stored, and the `PutBlob`s of bytes the pack held that were refused.
    retried: usize,
    held_refused: usize,
}

/// One client of the pack scenario.
struct BlobWriter {
    client: Client,
    rng: Rng,
    me: u64,
    round: u64,
    pack: Arc<Watched>,
    stored: Arc<Mutex<Stored>>,
    context: String,
}

impl BlobWriter {
    async fn run(mut self) {
        for step in 0_u64.. {
            if self.pack.is_done() {
                return;
            }
            let answer = match self.rng.below(12) {
                0..=2 => self.put_new().await,
                3 | 4 => self.put_a_refused_one().await,
                5 => self.put_a_held_one().await,
                6 | 7 => self.read().await,
                8 | 9 => self.document(step, true).await,
                10 => self.document(step, false).await,
                _ => self.commit().await,
            };
            if let Err(status) = answer {
                // Everything but a `PutBlob` is served wherever the pack is.
                return self.pack.lost(&status, &self.context);
            }
        }
    }

    /// `PutBlob` of bytes the pack does not hold: refused with the pack away and only then.
    async fn store(&mut self, data: Vec<u8>) -> Result<bool, Status> {
        let sent = self.pack.now();
        let answer = self.client.put_blob(blob_of(data.clone())).await;
        let mut stored = self.stored.lock().unwrap();
        match answer {
            Ok(answer) => {
                self.pack.judge(sent, None, &self.context);
                let reference = stored_reference(answer.into_inner(), &data, &self.context);
                stored.held.push((reference, data));
                Ok(true)
            }
            Err(status) if answered(&status) => {
                self.pack.judge(sent, Some(&status), &self.context);
                stored.refused.push(data);
                Ok(false)
            }
            Err(status) => {
                if self.pack.away_since(sent) {
                    stored.refused.push(data);
                }
                Err(status)
            }
        }
    }

    /// New bytes: half of them over the 64 KiB up to which a blob is bound in one append (SPEC §9.1.1), so a move may
    /// come between the append of its chunk and the one that binds it.
    async fn put_new(&mut self) -> Result<(), Status> {
        let size = 16 + self.rng.below(4096) + self.rng.below(2) * 65_536;
        let data = drawn_bytes(&mut self.rng, usize::try_from(size).unwrap());
        self.store(data).await.map(drop)
    }

    /// Bytes that were refused, sent again: whatever the refusal left in the pack, they are stored once it is back.
    async fn put_a_refused_one(&mut self) -> Result<(), Status> {
        let data = self.stored.lock().unwrap().refused.pop();
        let Some(data) = data else {
            return self.put_new().await;
        };
        if self.store(data).await? {
            self.stored.lock().unwrap().retried += 1;
        }
        Ok(())
    }

    /// Bytes the pack holds, sent again: refused as new ones are, since the server appends a blob's bytes before it
    /// knows that they are there (SPEC §9.3). Otherwise the answer is the first one's reference.
    async fn put_a_held_one(&mut self) -> Result<(), Status> {
        let Some((_, first, data)) = self.a_blob() else {
            return self.put_new().await;
        };
        let sent = self.pack.now();
        let answer = self.client.put_blob(blob_of(data.clone())).await;
        let context = &self.context;
        match answer {
            Ok(answer) => {
                self.pack.judge(sent, None, context);
                let again = stored_reference(answer.into_inner(), &data, context);
                assert_eq!(again, first, "{context}");
            }
            Err(status) if answered(&status) => {
                self.pack.judge(sent, Some(&status), context);
                self.stored.lock().unwrap().held_refused += 1;
            }
            Err(status) => return Err(status),
        }
        Ok(())
    }

    fn a_blob(&mut self) -> Option<(usize, proto::BlobRef, Vec<u8>)> {
        let stored = self.stored.lock().unwrap();
        let count = stored.held.len() as u64;
        let at = usize::try_from(self.rng.below(count.max(1))).unwrap();
        let (reference, data) = stored.held.get(at)?;
        Some((at, reference.clone(), data.clone()))
    }

    async fn read(&mut self) -> Result<(), Status> {
        let Some((_, reference, data)) = self.a_blob() else {
            return Ok(());
        };
        let read = self.client.get_blob(getting_blob(&reference)).await?;
        // Not `assert_eq!`: a failure would print both blobs.
        assert!(
            read.into_inner().data == data,
            "{}: GetBlob of {reference:?} is not the bytes that were put",
            self.context
        );
        Ok(())
    }

    /// A `Put` of one document, naming a held blob or none.
    async fn document(&mut self, step: u64, with_a_blob: bool) -> Result<(), Status> {
        let id = format!("r{}c{}s{step}", self.round, self.me);
        let blob = if with_a_blob { self.a_blob() } else { None };
        let text = blob.as_ref().map_or_else(
            || bare(&id),
            |(_, reference, _)| crash::naming(&id, reference),
        );
        let message = putting(FILES, vec![text]);
        self.client.put(support::sent(vec![message])).await?;
        let mut stored = self.stored.lock().unwrap();
        stored.documents.insert(id, blob.map(|(at, ..)| at));
        Ok(())
    }

    async fn commit(&mut self) -> Result<(), Status> {
        self.client.commit(proto::CommitRequest {}).await.map(drop)
    }
}

/// The database, opened by the embedded API as a writer: every blob that was answered, whole; every document that was,
/// with its blob; and no blob of a refused `PutBlob`.
fn assert_blobs_in_the_file(path: &Path, stored: &Stored, context: &str) {
    use sha2::Digest as _;
    let db = Db::open(path).unwrap();
    for (reference, data) in &stored.held {
        let read = blob_in(&db, reference)
            .unwrap_or_else(|err| panic!("{context}: lost {reference:?}: {err}"));
        assert!(read == *data, "{context}: {reference:?} is not its bytes");
    }
    let (some, _) = stored.held.first().unwrap();
    for data in &stored.refused {
        let digest = sha2::Sha256::digest(data);
        let absent = proto::BlobRef {
            blob_id: hex(&digest),
            size: data.len() as u64,
            ..some.clone()
        };
        let read = blob_in(&db, &absent).map(|read| read.len());
        let code = read.as_ref().map_err(persia::Error::code);
        assert_eq!(
            code,
            Err(persia::ErrorCode::NotFound),
            "{context}: a refused blob of {} bytes is there",
            data.len()
        );
    }
    let files = db.collection(FILES).unwrap();
    for (id, blob) in &stored.documents {
        let text = files.get_json(id).unwrap();
        let text = text.unwrap_or_else(|| panic!("{context}: lost the document {id:?}"));
        if let Some(at) = blob {
            let (reference, _) = stored.held.get(*at).unwrap();
            assert_eq!(
                crash::named_by(&parsed(&text)),
                *reference,
                "{context}: {id:?}"
            );
        }
    }
    db.close().unwrap();
}

/// The blob pack is moved away and back under four clients that put blobs, documents and commits, and read blobs. Only
/// a `PutBlob` is refused, as `PERSIA_CONFLICT`, with the pack away and only then; its bytes are stored when they are
/// sent again with the pack back. Documents, also ones that name a blob, commits and `GetBlob` are served throughout, and
/// both health checks stay 200. The first round ends by a kill with the pack away, which the operator then puts
/// back; the second by a clean stop. After each the pack has every blob that was answered and none that was refused.
#[test]
fn a_pack_moved_away_and_back_under_load_refuses_blob_writes_alone_and_keeps_what_was_answered() {
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = clients_runtime();
    let stored = Arc::new(Mutex::new(Stored::default()));
    let (mut written, mut refused) = (0, 0);
    for round in 0..2_u64 {
        let context = format!("seed {seed}, a pack moved under load, round {round}");
        let server = Server::start(&path, &context);
        if round == 0 {
            // The first blob makes the pack.
            let runtime = support::Runtime::new();
            let mut client = runtime.client(server.addr);
            runtime
                .within(LIMIT, client.create_collection(named(FILES)))
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
            let data = b"the first blob".to_vec();
            let first = put_blob(&runtime, &mut client, blob_of(data.clone())).unwrap();
            let reference = stored_reference(first, &data, &context);
            stored.lock().unwrap().held.push((reference, data));
        }
        let pack = Watched::new(&pack_of(&path), &dir.path().join("pack-aside"));
        let addr = server.addr;
        let clients: Vec<_> = (0..CLIENTS)
            .map(|me| {
                let rng = Rng::new(seed, 0x3013_0033_0000 | (round << 8) | me);
                let (pack, stored) = (Arc::clone(&pack), Arc::clone(&stored));
                let context = context.clone();
                runtime.spawn(async move {
                    let client = reading_blobs(connect(addr).await.unwrap());
                    let writer = BlobWriter {
                        client,
                        rng,
                        me,
                        round,
                        pack,
                        stored,
                        context,
                    };
                    writer.run().await;
                })
            })
            .collect();
        let mut rng = Rng::new(seed, 0x3013_0033 | (round << 32));
        healthy_until(&server, &clients, &pack.written, 3, &context);
        pack.move_about(&server, &clients, &mut rng, 5, &context);
        pack.move_away_and_refuse(&server, &clients, &context);
        if round == 0 {
            pack.kill(server);
            join(&runtime, clients, &context);
            pack.move_back();
        } else {
            pack.move_back();
            healthy_until(&server, &clients, &pack.written, 3, &context);
            pack.done.store(true, Ordering::SeqCst);
            join(&runtime, clients, &context);
            server.stop_cleanly(&context);
        }
        verify(&path, &context);
        assert_blobs_in_the_file(&path, &stored.lock().unwrap(), &context);
        written += pack.written.load(Ordering::SeqCst);
        refused += pack.refused.load(Ordering::SeqCst);
    }
    let stored = stored.lock().unwrap();
    println!(
        "moved: seed {seed}, a pack: {written} PutBlobs answered OK, {refused} refused ({} of them of bytes the \
         pack held); of the others {} were stored when sent again and {} never; {} documents put",
        stored.held_refused,
        stored.retried,
        stored.refused.len(),
        stored.documents.len()
    );
}
