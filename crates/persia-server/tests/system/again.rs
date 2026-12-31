//! Blobs put again, on the binary, under `kill -9` (SPEC §9.2, §9.3, §12.2 "The same bytes put twice are one blob";
//! ROADMAP 13.0.31): a put of bytes the pack holds, or that another client is putting at that moment, is answered from
//! the pack's index and writes nothing. What a kill could break is the answer (a reference to a blob the pack does not
//! hold) and the bound on the file (the bytes of the duplicates).
//!
//! `crash` holds what a blob's first answer promises. Here most calls are duplicates, and the length of the pack is
//! held to an account of every copy that could have been written.

use super::*;

/// The clients of a round. More than the write gate lets in, so duplicates wait there while the first put runs.
const CLIENTS: usize = 6;

/// What a blob may add to the pack beside its bytes: the headers, the padding and the CRCs of its frames, and its manifest
/// (SPEC §9.3, §9.1.1). Its frames take less than 400 bytes for the five chunks at most of this scenario.
const FRAMES: u64 = 1_024;

/// The bytes of a pack that holds no blob (SPEC §9.3): its header and its two superblocks.
const EMPTY_PACK: u64 = 12_288;

/// One content of the scenario, and what the clients know of it.
struct Content {
    data: Arc<Vec<u8>>,
    /// The first answer's reference: from then on the pack holds the blob.
    stored: Option<proto::BlobRef>,
    /// The puts sent to the running server before the first answer, and those of them whose client went away: each of the
    /// second kind leaves its place at the write gate while its job may still run.
    before: u64,
    given_up: u64,
    /// The copies that the servers killed so far, and this one, may have written.
    copies: u64,
}

impl Content {
    fn new(data: Vec<u8>) -> Self {
        Self {
            data: Arc::new(data),
            stored: None,
            before: 0,
            given_up: 0,
            copies: 0,
        }
    }

    /// Adds the copies the server that just ended may have written: SPEC §12.2, at most one for each job the database runs
    /// at a time, so no more than the write gate lets in and the puts whose clients went away (each gives its place back
    /// while its job runs); and never more than were sent before the first answer. A put sent after it writes none.
    fn settle(&mut self, gate: u64) {
        self.copies += self.before.min(gate + self.given_up);
        (self.before, self.given_up) = (0, 0);
    }

    /// The most bytes of the pack that are this content's.
    fn most(&self) -> u64 {
        self.copies * (self.data.len() as u64 + FRAMES)
    }
}

#[derive(Default)]
struct State {
    contents: Vec<Content>,
    /// For the report: the puts sent while another of the same new bytes was unanswered, and those sent after an answer.
    racing: usize,
    after: usize,
    /// Duplicates answered after the first answer, and their bytes: what the pack grew by before 13.0.31.
    answered_again: usize,
    bytes_again: u64,
}

impl State {
    /// A put of the content `at` is on its way: its bytes.
    fn sending(&mut self, at: usize) -> Arc<Vec<u8>> {
        let blob = self.contents.get_mut(at).unwrap();
        if blob.stored.is_some() {
            self.after += 1;
        } else {
            self.racing += usize::from(blob.before > 0);
            blob.before += 1;
        }
        Arc::clone(&blob.data)
    }

    /// The answer to a put of the content `at`: the reference every answer to these bytes carries.
    #[track_caller]
    fn answered(&mut self, at: usize, was_stored: bool, answer: proto::BlobRef, context: &str) {
        let blob = self.contents.get_mut(at).unwrap();
        if was_stored {
            self.answered_again += 1;
            self.bytes_again += blob.data.len() as u64;
        }
        match &blob.stored {
            Some(first) => assert_eq!(answer, *first, "{context}: content {at}: one blob"),
            None => blob.stored = Some(answer),
        }
    }

    fn most_bytes(&self) -> u64 {
        EMPTY_PACK + self.contents.iter().map(Content::most).sum::<u64>()
    }
}

/// How many `PutBlob`s the server submits at a time: the write gate of the binary (SPEC §14).
fn gate() -> u64 {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    persia_server::write_permits(cores.min(4)) as u64
}

fn length_of_the_pack(path: &Path) -> u64 {
    std::fs::metadata(pack_of(path)).map_or(0, |pack| pack.len())
}

/// One client: every new content of the round, which the others put at the same time, then what it draws, until the
/// server is gone.
struct Again {
    client: Client,
    rng: Rng,
    state: Arc<Mutex<State>>,
    answers: Arc<AtomicUsize>,
    /// Whether it puts new bytes too, or only what the pack holds.
    new_ones: bool,
    context: String,
}

impl Again {
    async fn run(mut self, new: std::ops::Range<usize>, start: Arc<tokio::sync::Barrier>) {
        for (step, at) in new.enumerate() {
            // Counted as sent before any of the others can be answered: the first content is raced by every client.
            let data = self.state.lock().unwrap().sending(at);
            if step == 0 {
                start.wait().await;
            }
            if self.put(at, data).await.is_err() {
                return;
            }
        }
        loop {
            let at = self.draw();
            let data = self.state.lock().unwrap().sending(at);
            let put = if self.rng.below(8) == 0 {
                self.give_up(at, data).await
            } else {
                self.put(at, data).await
            };
            if put.is_err() {
                return;
            }
        }
    }

    /// Which content the next put is of: one in five times one of this client's own that nobody has, else any there is,
    /// of any round, which another client may be putting now. Without new ones, any there is.
    fn draw(&mut self) -> usize {
        let mut state = self.state.lock().unwrap();
        if self.new_ones && self.rng.below(5) == 0 {
            let len = 8_192 + usize::try_from(self.rng.below(150_000)).unwrap();
            state
                .contents
                .push(Content::new(drawn_bytes(&mut self.rng, len)));
            state.contents.len() - 1
        } else {
            usize::try_from(self.rng.below(state.contents.len() as u64)).unwrap()
        }
    }

    /// An error is the server gone.
    async fn put(&mut self, at: usize, data: Arc<Vec<u8>>) -> Result<(), ()> {
        let was_stored = self.is_stored(at);
        let answer = self.client.put_blob(blob_of(data.to_vec())).await;
        let answer = match answer {
            Ok(answer) => answer.into_inner(),
            Err(status) => {
                crash::gone(&status, &self.context);
                return Err(());
            }
        };
        let answer = stored_reference(answer, &data, &self.context);
        let mut state = self.state.lock().unwrap();
        state.answered(at, was_stored, answer, &self.context);
        self.answers.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    /// A put whose client goes away after at most 2 ms: its job may be queued, running, or done.
    async fn give_up(&mut self, at: usize, data: Arc<Vec<u8>>) -> Result<(), ()> {
        let wait = Duration::from_micros(self.rng.below(2_000));
        if let Ok(answered) = tokio::time::timeout(wait, self.put(at, data)).await {
            return answered;
        }
        let mut state = self.state.lock().unwrap();
        state.contents.get_mut(at).unwrap().given_up += 1;
        Ok(())
    }

    fn is_stored(&self, at: usize) -> bool {
        let state = self.state.lock().unwrap();
        state.contents.get(at).unwrap().stored.is_some()
    }
}

/// The clients on one server and its kill, after a drawn number of answers: with new bytes, which all of them put first, or
/// with what the pack holds alone, and then at least twenty of those are answered.
fn killed_among_duplicates(
    runtime: &tokio::runtime::Runtime,
    server: Server,
    (round, new_ones, rng): (u64, bool, &mut Rng),
    state: &Arc<Mutex<State>>,
    context: &str,
) {
    let first = state.lock().unwrap().contents.len();
    // A blob of two chunks once: longer ones only write more. Then one of one chunk, and one that is inside its manifest
    // (SPEC §9.1.1), whose bind is another path.
    let large = if round == 0 { 4_194_305 } else { 700_000 };
    let lens = [large, 70_000, 40_000];
    let lens = if new_ones { &lens[..] } else { &[] };
    for len in lens.iter().copied() {
        let blob = Content::new(drawn_bytes(rng, len));
        state.lock().unwrap().contents.push(blob);
    }
    let new = first..first + lens.len();
    let answers = Arc::new(AtomicUsize::new(0));
    let start = Arc::new(tokio::sync::Barrier::new(CLIENTS));
    let clients: Vec<_> = (0..CLIENTS)
        .map(|me| {
            let client = runtime.block_on(connect(server.addr)).unwrap();
            let again = Again {
                client,
                rng: Rng::new(
                    seed(),
                    0xA6A1_0000 | round << 8 | u64::from(new_ones) << 7 | me as u64,
                ),
                state: Arc::clone(state),
                answers: Arc::clone(&answers),
                new_ones,
                context: context.to_owned(),
            };
            runtime.spawn(again.run(new.clone(), Arc::clone(&start)))
        })
        .collect();

    let at_least = if new_ones { 0 } else { 20 };
    let target = at_least + usize::try_from(rng.below(40)).unwrap();
    let delay = Duration::from_micros(rng.below(3_000));
    let began = Instant::now();
    while answers.load(Ordering::SeqCst) < target {
        assert!(
            began.elapsed() < LIMIT,
            "{context}: {answers:?} answers of {target}: {}",
            server.log()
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
}

/// The server that opened what the kill left: every answered content reads back whole, and put again leaves the pack as
/// it is, byte for byte. A content whose puts were all cut is put now, and is stored once at most.
fn assert_kept_and_put_again(server: &Server, path: &Path, state: &Mutex<State>, context: &str) {
    let runtime = support::Runtime::new();
    let mut client = reading_blobs(runtime.client(server.addr));
    let mut state = state.lock().unwrap();
    let (stored, cut): (Vec<_>, Vec<_>) =
        (0..state.contents.len()).partition(|at| state.contents.get(*at).unwrap().stored.is_some());
    let before = std::fs::read(pack_of(path)).unwrap_or_default();
    for at in stored {
        let blob = state.contents.get(at).unwrap();
        let (data, reference) = (Arc::clone(&blob.data), blob.stored.clone().unwrap());
        let read = get_blob(&runtime, &mut client, &reference).unwrap_or_else(|status| {
            panic!(
                "{context}: lost the content {at}, {reference:?}, which was answered: {status:?}"
            )
        });
        // Not `assert_eq!`: a failure would print both blobs.
        assert!(read == *data, "{context}: content {at} is not its bytes");
        let again = put_blob(&runtime, &mut client, blob_of(data.to_vec()))
            .unwrap_or_else(|status| panic!("{context}: content {at} again: {status:?}"));
        assert_eq!(again.blob_ref, Some(reference), "{context}: content {at}");
    }
    let after = std::fs::read(pack_of(path)).unwrap_or_default();
    assert!(
        before == after,
        "{context}: the blobs put again changed the pack, of {} bytes before and {} after",
        before.len(),
        after.len()
    );
    for at in cut {
        let data = Arc::clone(&state.contents.get(at).unwrap().data);
        let was = length_of_the_pack(path);
        let answer = put_blob(&runtime, &mut client, blob_of(data.to_vec()))
            .unwrap_or_else(|status| panic!("{context}: content {at}, cut before: {status:?}"));
        let reference = stored_reference(answer, &data, context);
        // Nothing at all, if the cut put had bound it. The first blob of a database makes the pack too.
        let grown = length_of_the_pack(path) - was.max(EMPTY_PACK);
        assert!(
            grown <= data.len() as u64 + FRAMES,
            "{context}: content {at} of {} bytes added {grown}",
            data.len()
        );
        let blob = state.contents.get_mut(at).unwrap();
        blob.stored = Some(reference.clone());
        blob.copies += 1;
        let read = get_blob(&runtime, &mut client, &reference)
            .unwrap_or_else(|status| panic!("{context}: content {at}: {status:?}"));
        assert!(read == *data, "{context}: content {at} is not its bytes");
    }
}

/// ROADMAP 13.0.31 under `kill -9`, round after round on one file. Six clients put the same new bytes at the same moment,
/// then again and again what any of them put in any round, with calls that their clients give up among them, until the
/// kill. Then:
///
/// - the pack of the killed server is no longer than every copy that could have been written: for each content, the puts
///   sent before its first answer, at most as many as can run at once. A put sent after an answer adds
///   nothing, whatever ran beside it;
/// - the server that opens it reads back every answered blob whole, the ones answered from the pack's index included, and
///   the same bytes put again leave the file as it is, byte for byte: one after the other, and then by the six clients at
///   once until that server is killed too.
///
/// It fails for a duplicate that writes, before or after a restart, and for an answer given for a blob whose bind is not
/// in the file yet. SIGKILL keeps the page cache, so nothing
/// here shows that a sync ran: `persia-blob`'s pack tests do, on files that lose what was not synced.
///
/// `PERSIA_SYSTEM_AGAIN_ROUNDS=<n>` is the long loop.
#[test]
fn blobs_put_again_under_kills_are_kept_and_add_nothing_to_the_pack() {
    let rounds = count("PERSIA_SYSTEM_AGAIN_ROUNDS", 5);
    let seed = seed();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = clients_runtime();
    let state = Arc::new(Mutex::new(State::default()));

    for round in 0..rounds {
        let context = format!("seed {seed}, blobs again, round {round}");
        let mut rng = Rng::new(seed, 0xA6A1_B10B_0000 | round);
        let server = Server::start(&path, &context);
        killed_among_duplicates(&runtime, server, (round, true, &mut rng), &state, &context);
        let most = {
            let mut state = state.lock().unwrap();
            state.contents.iter_mut().for_each(|c| c.settle(gate()));
            state.most_bytes()
        };
        let left = length_of_the_pack(&path);
        assert!(
            left <= most,
            "{context}: the pack has {left} bytes, and at most {most} were to be written"
        );
        verify(&path, &context);

        let server = Server::start(&path, &context);
        assert_kept_and_put_again(&server, &path, &state, &context);
        let before = std::fs::read(pack_of(&path)).unwrap();
        killed_among_duplicates(&runtime, server, (round, false, &mut rng), &state, &context);
        let after = std::fs::read(pack_of(&path)).unwrap();
        assert!(
            before == after,
            "{context}: duplicates alone changed the pack, of {} bytes before and {} after",
            before.len(),
            after.len()
        );
    }

    let context = format!("seed {seed}, blobs again, after {rounds} rounds");
    let state = state.lock().unwrap();
    let db = Db::open(&path).unwrap();
    for (at, blob) in state.contents.iter().enumerate() {
        let reference = blob.stored.as_ref().unwrap();
        let read = blob_in(&db, reference)
            .unwrap_or_else(|err| panic!("{context}: content {at} in the file: {err}"));
        assert!(read == *blob.data, "{context}: content {at} in the file");
    }
    db.close().unwrap();
    let (pack, once) = (
        length_of_the_pack(&path),
        state
            .contents
            .iter()
            .map(|c| c.data.len() as u64)
            .sum::<u64>(),
    );
    println!(
        "crash loop, blobs again: seed {seed}, {rounds} rounds: {} contents of {once} bytes; {} puts sent while the first \
         of those bytes was unanswered, {} after it, {} of these answered, {} bytes; the pack has {pack} bytes, at most \
         {} by the account",
        state.contents.len(),
        state.racing,
        state.after,
        state.answered_again,
        state.bytes_again,
        state.most_bytes(),
    );
    assert!(
        rounds == 0 || (state.racing >= CLIENTS - 1 && state.answered_again > CLIENTS),
        "{context}: no duplicate raced a first put, or none was answered"
    );
}
