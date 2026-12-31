//! A stop with work in flight that the other scenarios do not hold there (SPEC §14, §12.2 "The stop"; ROADMAP
//! 13.0.10): searches that run when the bound passes, writes in flight when a second signal comes, and a kill in
//! the middle of a stop.
//!
//! The binary has no test hooks, so nothing here places a job: the load is closed-loop (each client sends its next
//! call when the last was answered), and every assertion is an invariant of whatever was in flight. What was in
//! flight is counted and printed, not asserted beyond what the load makes certain.

use std::io::{Read as _, Write as _};
use std::os::unix::process::ExitStatusExt as _;

use super::*;

/// A server over the database at `path`, started with `flags` after the ones every scenario gives.
pub(super) fn started_with(path: &Path, flags: &[&str], context: &str) -> Server {
    let mut command = command(path);
    command.args(flags);
    Server::launch(command).unwrap_or_else(|(exit, log)| {
        panic!("{context}: the server ended ({exit}) before it listened:\n{log}")
    })
}

/// A peer that holds a stop to its bound, as `signals` builds one: it opens HTTP/2 (the preface and an empty
/// SETTINGS frame), reads the header of the transport's settings frame, so the server has accepted it, and says
/// nothing more, so it never acknowledges the shutdown.
fn holding_the_stop(addr: SocketAddr, context: &str) -> std::net::TcpStream {
    let mut silent = std::net::TcpStream::connect(addr).unwrap();
    silent.set_read_timeout(Some(LIMIT)).unwrap();
    silent.write_all(stop::PREFACE).unwrap();
    silent
        .write_all(&stop::frame(stop::SETTINGS, 0, 0, &[]))
        .unwrap();
    silent.read_exact(&mut [0; 9]).unwrap_or_else(|err| {
        panic!("{context}: the peer that holds the stop was not accepted: {err}")
    });
    silent
}

/// Waits, up to [`LIMIT`], until the server's log says that it saw the signal.
pub(super) fn wait_for_the_signal(server: &Server, context: &str) {
    let started = Instant::now();
    while !server.log().contains("SIGTERM") {
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the signal was not seen: {}",
            server.log()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Waits, up to [`LIMIT`], until the clients were answered `target` times.
pub(super) fn wait_for_answers(
    answers: &AtomicUsize,
    target: usize,
    server: &Server,
    context: &str,
) {
    let started = Instant::now();
    while answers.load(Ordering::SeqCst) < target {
        assert!(
            started.elapsed() < LIMIT,
            "{context}: the clients got {} answers of {target}:\n{}",
            answers.load(Ordering::SeqCst),
            server.log()
        );
        std::thread::sleep(Duration::from_micros(200));
    }
}

/// The words every document of [`a_collection_to_search`] holds, and the query for all of them.
const WORDS: usize = 24;

/// How many hits a search of [`SEARCHED`] asks for; every document matches.
const PAGE: usize = 100;

/// Creates the collection `notes` and puts `documents` documents into it: [`collections_to_search`] with one.
fn a_collection_to_search(server: &Server, documents: usize, context: &str) {
    collections_to_search(server, &["notes".to_owned()], documents, context);
}

/// Creates the collections `names`, each with a text field and a number, and puts `documents` documents into each,
/// every one holding all of the [`WORDS`] words three times over, in an order of its own. No call commits them.
///
/// The collections take turns, a message each: every collection has its own memtable, which the server flushes at
/// 64 MiB (some 65 000 of these documents) or once no write came for 10 s, so none of them is written by a flush
/// before the scenario starts, on a machine that puts a round of messages within those 10 s.
fn collections_to_search(server: &Server, names: &[String], documents: usize, context: &str) {
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    for name in names {
        let create = proto::CreateCollectionRequest {
            schema_json: format!(
                r#"{{"name": "{name}", "fields": {{"t": {{"type": "text", "stored": true}},
                    "n": {{"type": "i64", "stored": false}}}}}}"#
            ),
        };
        runtime
            .within(LIMIT, client.create_collection(create))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    }
    let ids: Vec<usize> = (0..documents).collect();
    let messages = ids
        .chunks(500)
        .flat_map(|ids| {
            let texts: Vec<String> = ids
                .iter()
                .map(|n| {
                    let words: Vec<String> = (0..3 * WORDS)
                        .map(|word| format!("w{:02}", (word + n) % WORDS))
                        .collect();
                    format!(r#"{{"id":"d{n}","n":{n},"t":"{}"}}"#, words.join(" "))
                })
                .collect();
            names.iter().map(move |name| putting(name, texts.clone()))
        })
        .collect();
    put(&runtime, &mut client, messages).unwrap_or_else(|status| panic!("{context}: {status:?}"));
}

/// The request of the searches: every word, no relaxation (so no time budget cuts it, SPEC §7.6), ids only.
fn searched() -> String {
    let words: Vec<String> = (0..WORDS).map(|word| format!("w{word:02}")).collect();
    format!(
        r#"{{"q": "{}", "relax": false, "limit": {PAGE}, "projection": "none"}}"#,
        words.join(" ")
    )
}

/// How one closed loop of searches ended.
struct Searched {
    /// The searches this loop was answered OK.
    answered: usize,
    /// The status that ended the loop, and when the client read it.
    status: Status,
    read: Instant,
}

/// A closed loop of searches on `client`: the next is sent when the last was answered, until one fails. Each OK
/// answer is checked: a page of [`PAGE`] hits.
async fn searching_in_a_loop(mut client: Client, me: usize, answers: Arc<AtomicUsize>) -> Searched {
    let request = searched();
    let mut answered = 0;
    loop {
        match client.search(searching("notes", &request, 0)).await {
            Ok(found) => {
                let response = parsed(&found.into_inner().response_json);
                let hits = response.get("hits").unwrap().as_array().unwrap().len();
                assert_eq!(hits, PAGE, "search loop {me}: {response}");
                answered += 1;
                answers.fetch_add(1, Ordering::SeqCst);
            }
            Err(status) => {
                return Searched {
                    answered,
                    status,
                    read: Instant::now(),
                };
            }
        }
    }
}

/// A stop that its bound of one second cut: status 0, no sooner than the bound and within this scenario's ceiling
/// of 60 s, and the one warning of the bound, which prints the bound the server used.
pub(super) fn assert_cut_at_one_second(exit: ExitStatus, took: Duration, log: &str, context: &str) {
    assert_eq!(exit.code(), Some(0), "{context}: {log}");
    assert!(
        took >= Duration::from_secs(1),
        "{context}: the stop took {took:?}, less than the bound: {log}"
    );
    assert!(
        took < STOP_CEILING,
        "{context}: the stop took {took:?}: {log}"
    );
    assert!(
        log.contains("SIGTERM") && log.contains("stopped"),
        "{context}: {log}"
    );
    assert_eq!(
        log.matches(CUT_AT_THE_BOUND).count(),
        1,
        "{context}: one warning for the bound: {log}"
    );
    assert!(
        log.contains("connections are still open after 1s"),
        "{context}: the bound is 1 second: {log}"
    );
    assert!(!log.contains("panicked"), "{context}: {log}");
}

/// The database at `path` was closed and holds what was answered: every one of the `documents` documents of the
/// `Put` into `notes`, which no call committed. And the writer's lock is free.
fn assert_the_put_is_kept(path: &Path, documents: usize, context: &str) {
    assert_the_puts_are_kept(path, &["notes".to_owned()], documents, context);
}

/// [`assert_the_put_is_kept`] for [`collections_to_search`]: the collections `names`, in the order of their names
/// and no other, each with its `documents` documents.
fn assert_the_puts_are_kept(path: &Path, names: &[String], documents: usize, context: &str) {
    verify(path, context);
    let found = on_disk(path);
    assert_eq!(found.collection_names().unwrap(), names, "{context}");
    for name in names {
        let notes = found.collection(name).unwrap();
        for n in 0..documents {
            assert!(
                notes.get(&format!("d{n}")).unwrap().is_some(),
                "{context}: the document d{n} of the answered put into {name} is gone"
            );
        }
    }
    drop(found);
    let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
    db.close().unwrap();
}

/// ROADMAP 13.0.10's [T], its first half, on the binary (SPEC §14): a stop with searches running when the bound
/// passes closes the database and exits 0 within a stated time.
///
/// The load makes the running searches certain without a hook: 16 closed loops of `Search` over 4 connections,
/// against a pool of at most 4 threads (`min(4, cores)`), so from the first answers on a search is running at every
/// moment and others are queued behind it, also when `--shutdown-timeout 1` passes. Reads are served during a stop,
/// so these loops hold it to the bound (§14: "clients that keep calling, reads included, hold it to the bound").
///
/// Then: no search is answered `PERSIA_CLOSED` before the bound (the clock starts before the signal, so the bound
/// cannot seem early); at least one loop reads `UNAVAILABLE` with `PERSIA_CLOSED` and a request id: the bound's
/// answer, which a running search is cancelled for and a queued one dropped for, or the same status from the
/// closing server for a search that reached it after the bound, which this test cannot tell apart; the server logs its one warning with
/// the bound it used, and exits 0 at least 1 s and less than 60 s after the signal (the ceiling is this test's, for
/// the close, the second the server still serves its connections after a cut, and a loaded machine); and the file
/// opens again with every document of the answered `Put`. A loop whose call raced the shutdown may read a status
/// its own transport made (§12.2 "Errors"): told apart, counted, printed.
///
/// One second of real time, by design: the bound is a timer.
#[test]
fn searches_running_at_the_bound_are_answered_and_the_stop_exits_in_time() {
    const DOCUMENTS: usize = 2_000;
    const LOOPS: usize = 16;
    let context = "searches running at the bound";
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let mut server = started_with(&path, &["--shutdown-timeout", "1"], context);
    a_collection_to_search(&server, DOCUMENTS, context);

    let runtime = clients_runtime();
    let answers = Arc::new(AtomicUsize::new(0));
    let addr = server.addr;
    let connections: Vec<Client> = (0..4)
        .map(|_| runtime.block_on(connect(addr)).unwrap())
        .collect();
    let loops: Vec<_> = (0..LOOPS)
        .map(|me| {
            let client = connections[me % connections.len()].clone();
            runtime.spawn(searching_in_a_loop(client, me, Arc::clone(&answers)))
        })
        .collect();
    drop(connections);
    // Every loop is in its cycle: more answers than loops, twice over.
    wait_for_answers(&answers, 4 * LOOPS, &server, context);

    let before = answers.load(Ordering::SeqCst);
    let signalled = Instant::now();
    server.signal("-TERM");
    let exit = server.exit();
    let took = signalled.elapsed();
    let log = server.log();
    let bound = Duration::from_secs(1);

    assert_cut_at_one_second(exit, took, &log, context);

    let (mut closed, mut transport) = (0, Vec::new());
    let during = answers.load(Ordering::SeqCst) - before;
    let mut total = 0;
    let mut earliest = None;
    for (me, ended) in loops.into_iter().enumerate() {
        let ended = runtime
            .block_on(async { tokio::time::timeout(LIMIT, ended).await })
            .unwrap_or_else(|_| panic!("{context}: loop {me} did not see the stop"))
            .unwrap_or_else(|panic| panic!("{context}: loop {me} failed: {panic}"));
        let status = &ended.status;
        if answered(status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            let id = request_id(status.metadata()).unwrap();
            assert!(is_generated(&id), "{context}: {status:?}");
            // A read is served until the bound: its refusal is never read before the bound can have passed.
            let after = ended.read.duration_since(signalled);
            assert!(
                after >= bound,
                "{context}: loop {me} read PERSIA_CLOSED {after:?} after the signal, before the bound: {log}"
            );
            earliest = Some(earliest.map_or(after, |first: Duration| first.min(after)));
            closed += 1;
        } else {
            assert_eq!(error_code(status), None, "{context}: {status:?}");
            transport.push(format!("{:?} ({})", status.code(), status.message()));
        }
        total += ended.answered;
    }
    assert!(
        closed >= 1,
        "{context}: no loop was answered PERSIA_CLOSED; transport statuses: {transport:?}\n{log}"
    );

    assert_the_put_is_kept(&path, DOCUMENTS, context);
    println!(
        "in flight: {context}: exit 0 in {took:?}; {before} searches answered before the signal, {during} \
         between the signal and the end, {total} in all; {closed} of {LOOPS} loops read PERSIA_CLOSED, the first {earliest:?} \
         after the signal; {} read a transport status: {transport:?}",
        transport.len()
    );
}

/// What one writer was told.
pub(super) struct Written {
    /// The ids of every document of a `Put` stream that was answered OK.
    pub(super) answered: BTreeSet<String>,
    /// The ids of the stream that the failed call was sending, in the order sent; empty when it was a `Commit`.
    pub(super) doubt: Vec<String>,
    pub(super) commits: usize,
    /// The call that failed, and its status.
    pub(super) last: &'static str,
    pub(super) status: Status,
}

/// `message` as a request that carries `key`, for a server that asks its calls for one (SPEC §12.3), and as it is
/// for a server that asks for none.
pub(super) fn carrying<T>(message: T, key: Option<&str>) -> tonic::Request<T> {
    match key {
        Some(key) => support::with_key(message, key),
        None => tonic::Request::new(message),
    }
}

/// One writer, on a connection of its own, for its own collection `w{me}`, which exists: `Put` streams of one to
/// three messages of 1 to 32 documents, a `Commit` after every third, until a call fails. Then it closes its
/// connection.
async fn writer(addr: SocketAddr, me: u64, rng: Rng, answers: Arc<AtomicUsize>) -> Written {
    let client = connect(addr).await.unwrap();
    writing(client, None, me, rng, answers).await
}

/// The calls of [`writer`] on `client`, the writer's own connection however it was made (cleartext, or TLS with
/// or without a client certificate: `security`), each carrying `key` when the server asks for one.
pub(super) async fn writing(
    mut client: Client,
    key: Option<&'static str>,
    me: u64,
    mut rng: Rng,
    answers: Arc<AtomicUsize>,
) -> Written {
    let collection = format!("w{me}");
    let (mut answered, mut commits) = (BTreeSet::new(), 0);
    let mut n = 0_u64;
    loop {
        let (failed, last, doubt) = if n % 4 == 3 {
            let commit = carrying(proto::CommitRequest {}, key);
            let failed = client.commit(commit).await.err();
            commits += usize::from(failed.is_none());
            (failed, "Commit", Vec::new())
        } else {
            let mut ids = Vec::new();
            let messages: Vec<proto::PutRequest> = (0..=rng.below(3))
                .map(|message| {
                    let documents = (0..=rng.below(32)).map(|document| {
                        let id = format!("s{n}m{message}d{document}");
                        ids.push(id.clone());
                        bare(&id)
                    });
                    putting(&collection, documents.collect())
                })
                .collect();
            let stream = carrying(support::sent(messages), key);
            let failed = client.put(stream).await.err();
            if failed.is_none() {
                answered.extend(ids.drain(..));
            }
            (failed, "Put", ids)
        };
        if let Some(status) = failed {
            return Written {
                answered,
                doubt,
                commits,
                last,
                status,
            };
        }
        answers.fetch_add(1, Ordering::SeqCst);
        n += 1;
    }
}

pub(super) const WRITERS: u64 = 4;

/// A server over `path` with `flags`, the collections of [`WRITERS`] writers, and the writers started on `runtime`.
fn a_server_under_writers(
    path: &Path,
    flags: &[&str],
    runtime: &tokio::runtime::Runtime,
    stream: u64,
    answers: &Arc<AtomicUsize>,
    context: &str,
) -> (Server, Vec<tokio::task::JoinHandle<Written>>) {
    let server = started_with(path, flags, context);
    {
        let calls = support::Runtime::new();
        let mut client = calls.client(server.addr);
        for me in 0..WRITERS {
            calls
                .within(LIMIT, client.create_collection(named(&format!("w{me}"))))
                .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        }
    }
    let writers = (0..WRITERS)
        .map(|me| {
            let rng = Rng::new(seed(), (stream << 8) | me);
            runtime.spawn(writer(server.addr, me, rng, Arc::clone(answers)))
        })
        .collect();
    (server, writers)
}

/// What the writers were told, once each has seen its connection's end.
pub(super) fn told(
    runtime: &tokio::runtime::Runtime,
    writers: Vec<tokio::task::JoinHandle<Written>>,
    context: &str,
) -> Vec<Written> {
    let ended = writers.into_iter().enumerate().map(|(me, writer)| {
        runtime
            .block_on(async { tokio::time::timeout(LIMIT, writer).await })
            .unwrap_or_else(|_| panic!("{context}: writer {me} did not see the end"))
            .unwrap_or_else(|panic| panic!("{context}: writer {me} failed: {panic}"))
    });
    ended.collect()
}

/// What a restart finds, held to what the writers were told (SPEC §8.6, §12.2): a new server over the file opens
/// it, and each writer's collection holds every document of its answered streams, a prefix of the stream its failed
/// call was sending (at least the documents that status counted, if it counted any), and nothing else. Returns the
/// documents answered, and the documents kept of the streams in doubt, over the documents in doubt.
fn assert_nothing_answered_is_lost(path: &Path, written: &[Written], context: &str) -> String {
    verify(path, context);
    let server = Server::start(path, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let kept = held_to_what_was_told(written, context, |collection| {
        search(&runtime, &mut client, collection, EVERY_DOCUMENT)
    });
    drop(client);
    drop(runtime);
    server.stop_cleanly(context);
    kept
}

/// The check of [`assert_nothing_answered_is_lost`] on a server that serves the file again, however its caller
/// reaches it: `search` is the response of a `Search` for every document of a collection ([`EVERY_DOCUMENT`]).
pub(super) fn held_to_what_was_told(
    written: &[Written],
    context: &str,
    mut search: impl FnMut(&str) -> Result<String, Status>,
) -> String {
    let (mut answered, mut kept, mut doubt) = (0, 0, 0);
    for (me, written) in written.iter().enumerate() {
        let context = format!(
            "{context}: writer {me}, whose {} ended {:?}",
            written.last, written.status
        );
        let found =
            search(&format!("w{me}")).unwrap_or_else(|status| panic!("{context}: {status:?}"));
        let found: BTreeSet<String> = hit_ids(&found).into_iter().collect();
        assert!(found.len() < 10_000, "{context}: more than one page");
        let lost: Vec<&String> = written.answered.difference(&found).collect();
        assert!(
            lost.is_empty(),
            "{context}: {} documents of answered streams are gone: {lost:?}",
            lost.len()
        );
        let prefix = written
            .doubt
            .iter()
            .take_while(|id| found.contains(*id))
            .count();
        let counted: usize = put_count(&written.status).map_or(0, |count| count.parse().unwrap());
        assert!(
            prefix >= counted,
            "{context}: the status counted {counted} documents, and {prefix} of them are there"
        );
        assert_eq!(
            found.len(),
            written.answered.len() + prefix,
            "{context}: documents that are neither of an answered stream nor a prefix of the one in doubt \
             ({:?})",
            written.doubt
        );
        answered += written.answered.len();
        kept += prefix;
        doubt += written.doubt.len();
    }
    format!("{answered} documents answered, all there; {kept} of {doubt} in doubt kept")
}

/// How the writers' calls ended, for a report: the call and the status of each.
pub(super) fn endings(written: &[Written]) -> Vec<String> {
    let ending = |written: &Written| {
        let status = &written.status;
        let code = error_code(status)
            .map_or_else(|| format!("transport {:?}", status.code()), str::to_owned);
        format!("{} {code}", written.last)
    };
    written.iter().map(ending).collect()
}

/// A second signal with writes in flight, on the binary (SPEC §14: "A second signal ends the waits"; ROADMAP
/// 13.0.10): four writers send `Put` streams and `Commit`s when SIGTERM comes, and a second signal follows as soon
/// as the server has logged the first (two signals sent together may reach a process as one). A peer that never
/// acknowledges the shutdown holds the stop, under `--shutdown-timeout 30`, so the first signal alone would take
/// 30 seconds: the server exits 0 in less than 15 (this test's ceiling, half the bound), its log names the second
/// signal and not the bound, and after a restart every document of a stream that was answered OK is there; of the
/// stream a writer was sending, a prefix. A status the service answered is `PERSIA_CLOSED`; a writer may read a
/// status of its transport instead (§14: without the second after a bound, an answer not yet written is lost).
#[test]
fn a_second_signal_with_writes_in_flight_exits_at_once_and_loses_nothing_answered() {
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_SECOND_SIGNAL_ROUNDS", 3);
    let runtime = clients_runtime();
    for round in 0..rounds {
        let context = format!("a second signal under writes: seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x2516_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let answers = Arc::new(AtomicUsize::new(0));
        let flags = ["--shutdown-timeout", "30"];
        let stream = 0x2516_C11E_0000 | round;
        let (mut server, writers) =
            a_server_under_writers(&path, &flags, &runtime, stream, &answers, &context);
        let silent = holding_the_stop(server.addr, &context);
        let target = usize::try_from(10 + rng.below(30)).unwrap();
        wait_for_answers(&answers, target, &server, &context);
        std::thread::sleep(Duration::from_micros(rng.below(2_000)));

        let signalled = Instant::now();
        server.signal("-TERM");
        wait_for_the_signal(&server, &context);
        std::thread::sleep(Duration::from_micros(rng.below(2_000)));
        let at_the_second = answers.load(Ordering::SeqCst);
        server.signal(if round % 2 == 0 { "-TERM" } else { "-INT" });
        let exit = server.exit();
        let took = signalled.elapsed();
        let log = server.log();
        assert_eq!(exit.code(), Some(0), "{context}: {log}");
        assert!(
            log.contains("stopping: a second signal"),
            "{context}: {log}"
        );
        assert!(log.contains("stopped"), "{context}: {log}");
        assert!(!log.contains(CUT_AT_THE_BOUND), "{context}: {log}");
        assert!(!log.contains("panicked"), "{context}: {log}");
        assert!(
            took < Duration::from_secs(30),
            "{context}: the stop took {took:?}, with a bound of 30 s: {log}"
        );

        let written = told(&runtime, writers, &context);
        for written in &written {
            let status = &written.status;
            if answered(status) {
                assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
                assert_eq!(
                    error_code(status),
                    Some("PERSIA_CLOSED"),
                    "{context}: {status:?}"
                );
            } else {
                assert_eq!(error_code(status), None, "{context}: {status:?}");
            }
        }
        let kept = assert_nothing_answered_is_lost(&path, &written, &context);
        let commits: usize = written.iter().map(|written| written.commits).sum();
        println!(
            "in flight: {context}: exit 0 in {took:?}; {at_the_second} answers before the second signal, {} in \
             all, {commits} commits; {kept}; endings {:?}",
            answers.load(Ordering::SeqCst),
            endings(&written)
        );
        drop(silent);
    }
}

/// `kill -9` in the middle of a stop, on the binary (SPEC §8.6, §14; ROADMAP 13.0.10): four writers send `Put`
/// streams and `Commit`s when SIGTERM comes, and SIGKILL follows a drawn moment later. After a restart every
/// document of a stream that was answered OK is there, before the signal or during the stop; of the stream a
/// writer was sending, a prefix; and nothing else.
///
/// In the even rounds a peer that never acknowledges the shutdown holds the stop (`--shutdown-timeout 30`) and the
/// kill waits for the server's log of the signal, so the kill is certain to land in the stop, after the writes in
/// flight at the signal were answered or while they are: the process ends by the kill's signal, which is asserted.
/// In the odd rounds nothing holds the stop and the kill follows the signal without a wait, so it races the calls
/// in flight, the close and its final commit, and the exit: the round prints which came first.
#[test]
fn a_kill_during_the_stop_loses_nothing_answered() {
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_KILLED_STOP_ROUNDS", 4);
    let runtime = clients_runtime();
    for round in 0..rounds {
        let context = format!("a kill during the stop: seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x9516_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let answers = Arc::new(AtomicUsize::new(0));
        let flags = ["--shutdown-timeout", "30"];
        let stream = 0x9516_C11E_0000 | round;
        let (mut server, writers) =
            a_server_under_writers(&path, &flags, &runtime, stream, &answers, &context);
        let held = round % 2 == 0;
        let silent = held.then(|| holding_the_stop(server.addr, &context));
        let target = usize::try_from(10 + rng.below(30)).unwrap();
        wait_for_answers(&answers, target, &server, &context);
        std::thread::sleep(Duration::from_micros(rng.below(2_000)));

        server.signal("-TERM");
        if held {
            wait_for_the_signal(&server, &context);
        }
        std::thread::sleep(Duration::from_micros(rng.below(3_000)));
        // The kill of a process that has ended already changes nothing, and fails or not as the system likes.
        let _ = server.process.child.kill();
        let exit = server.process.child.wait().unwrap();
        server.process.read_to_the_end();
        let log = server.log();
        assert!(!log.contains("panicked"), "{context}: {log}");
        let ended = match (exit.signal(), exit.code()) {
            (Some(9), _) => "killed",
            (None, Some(0)) => "exited 0 before the kill",
            _ => panic!("{context}: the server ended with {exit}: {log}"),
        };
        if held {
            assert_eq!(
                ended, "killed",
                "{context}: a held stop ended by itself: {log}"
            );
        }
        drop(silent);

        let written = told(&runtime, writers, &context);
        let kept = assert_nothing_answered_is_lost(&path, &written, &context);
        println!(
            "in flight: {context}: {ended}, {}; {} answers; {kept}; endings {:?}",
            if log.contains("SIGTERM") {
                "its stop begun"
            } else {
                "before it logged the signal"
            },
            answers.load(Ordering::SeqCst),
            endings(&written)
        );
    }
}

/// What one round of [`a_commit_running_at_the_bound_is_answered_with_its_seq`] saw.
struct CommitAtTheBound {
    /// What the commit's client read.
    answer: Result<u64, Status>,
    /// How long after the signal it read that.
    read_after: Duration,
    exit: ExitStatus,
    exited_after: Duration,
    log: String,
    /// The committed seq before the commit was sent.
    before: u64,
}

/// One server with `--shutdown-timeout 1` over the collections `names` of `documents` documents each, that no call
/// committed; a `Commit`, which has all of them to write; and SIGTERM once the server has started it. `Stats`
/// queues no job, so three of them answered on the commit's connection, one after the other, show that the server
/// has read what the connection sent before them (the way of `tests/grpc/stop.rs`), on a machine of any pace. 30 ms
/// after the commit was sent, as it was before, a starved machine had not queued it (ROADMAP 13.0.49).
fn a_commit_under_a_stop(
    path: &Path,
    names: &[String],
    documents: usize,
    context: &str,
) -> CommitAtTheBound {
    let mut server = started_with(path, &["--shutdown-timeout", "1"], context);
    collections_to_search(&server, names, documents, context);
    let runtime = support::Runtime::new();
    let mut client = runtime.client(server.addr);
    let before = runtime
        .within(LIMIT, client.stats(proto::StatsRequest {}))
        .unwrap_or_else(|status| panic!("{context}: {status:?}"))
        .into_inner()
        .manifest_seq;
    let mut asking = client.clone();
    // The runtime has one thread, this one: the spawned call is sent while the calls after it are driven.
    let commit = runtime.spawn(async move {
        let answer = client.commit(proto::CommitRequest {}).await;
        (answer, Instant::now())
    });
    for _ in 0..3 {
        runtime
            .within(LIMIT, asking.stats(proto::StatsRequest {}))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
    }
    let signalled = Instant::now();
    server.signal("-TERM");
    let (answer, read) = runtime.within(LIMIT, commit).unwrap();
    // The client goes before the wait for the exit: nothing drives its runtime from here on, so its connection would
    // answer nothing and hold the exit for the second a server still serves its connections after a cut.
    drop(asking);
    drop(runtime);
    let exit = server.exit();
    CommitAtTheBound {
        answer: answer.map(|answer| answer.into_inner().manifest_seq),
        read_after: read.saturating_duration_since(signalled),
        exit,
        exited_after: signalled.elapsed(),
        log: server.log(),
        before,
    }
}

/// How many times over the work of a round must grow for a call that took `took` to last `target`: at least twice,
/// at most 16 times, so that one odd round asks for no absurd corpus.
fn growth(took: Duration, target: Duration) -> usize {
    let times = target.as_millis().div_ceil(took.as_millis().max(1));
    usize::try_from(times).unwrap_or(usize::MAX).clamp(2, 16)
}

/// SPEC §14 (ROADMAP 13.0.50), on the binary: a `Commit` that is still running when the stop bound passes is
/// answered with its `manifest_seq`, not with `PERSIA_CLOSED`. The service awaits the call past the bound, the close
/// waits for the write before it takes the database, and the answer is written before the process exits. The seq
/// the client read is one the file holds, with every document the commit covered, and the stop exits 0.
///
/// No hook makes the commit long: it has collections of 20 000 documents to write that no call committed. More
/// documents in one collection do not make it longer: at 64 MiB the server flushes a collection's memtable by
/// itself, and an optimized build never reached the second that way (ROADMAP 13.0.57). So the collections grow in
/// number, by what the first round's commit took, until the commit outlasts the bound on this machine, which the
/// round shows by its own clock (the answer came at least a second after the signal, and the server logged that
/// the bound cut its wait); a round whose commit ended before the bound says nothing, and is run again with more.
///
/// More than a second of real time, by design: the bound is a timer.
#[test]
fn a_commit_running_at_the_bound_is_answered_with_its_seq() {
    let documents = 20_000;
    let mut collections = 1;
    for attempt in 0..4 {
        let context = format!("a commit at the bound, {collections} times {documents} documents");
        let names: Vec<String> = (0..collections).map(|n| format!("notes{n:02}")).collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let round = a_commit_under_a_stop(&path, &names, documents, &context);
        let log = &round.log;
        let at_the_bound =
            round.read_after >= Duration::from_secs(1) && log.contains(CUT_AT_THE_BOUND);
        println!(
            "in flight: {context}: the commit read {:?} {:?} after the signal; exit {:?} after {:?}; running at \
             the bound: {at_the_bound}",
            round.answer.as_ref().map_err(error_code),
            round.read_after,
            round.exit.code(),
            round.exited_after
        );
        assert_eq!(round.exit.code(), Some(0), "{context}: {log}");
        assert!(!log.contains("panicked"), "{context}: {log}");
        // Whenever the commit ended, before the bound or after it, it was applied, so it is answered with its seq.
        let seq = round.answer.unwrap_or_else(|status| {
            panic!("{context}: a commit that was sent before the stop read {status:?}\n{log}")
        });
        assert!(seq > round.before, "{context}: {} -> {seq}", round.before);
        let found = on_disk(&path).committed_seq().unwrap();
        assert!(
            found >= seq,
            "{context}: answered {seq}, the file has {found}"
        );
        assert_the_puts_are_kept(&path, &names, documents, &context);
        if at_the_bound {
            assert_cut_at_one_second(round.exit, round.exited_after, log, &context);
            return;
        }
        assert!(attempt < 3, "{context}: no commit outlasted the bound");
        collections =
            (collections * growth(round.read_after, Duration::from_millis(2_500))).min(64);
    }
}

/// How many terms the request of [`searched_at_length`] has: every word of the corpus 42 times over.
const LONG_SEARCH_TERMS: usize = 42 * WORDS;

/// The request of a search that lasts: [`searched`] with every word 42 times over, 1 008 terms in a request of
/// about 4 KiB, its hits in the order of the number `n`. Every term matches every document, so each is one more
/// list to walk over the whole corpus, and the search's time grows with the corpus. By score it would not: once a
/// flush has written the documents to a segment, pruning ends that search in some 10 ms (ROADMAP 13.0.57).
fn searched_at_length() -> String {
    let words: Vec<String> = (0..LONG_SEARCH_TERMS)
        .map(|word| format!("w{:02}", word % WORDS))
        .collect();
    format!(
        r#"{{"q": "{}", "relax": false, "limit": {PAGE}, "projection": "none",
            "sort": [{{"field": "n", "order": "asc"}}]}}"#,
        words.join(" ")
    )
}

/// SPEC §14 (ROADMAP 13.0.48), on the binary: one search that lasts longer than `--shutdown-timeout` is answered
/// `PERSIA_CLOSED` at the bound, and the server exits 0 soon after. The service drops the call at the bound, which
/// cancels the search at its next check (ADR-0064 item 13). That the search's job itself stops there is not shown
/// here: the exit's ceiling is wide enough for a search that ran to its end before the final commit, so the job's
/// end at its next check rests on the tests of `persia` and of the request-id service, and this test shows the
/// answer at the bound and the exit.
///
/// No hook makes the search long: it walks 1 008 lists over a corpus that no call committed (measured in part 42:
/// 3.6 s over 20 000 documents in an optimized build, 2.3 s over 5 000 in a debug one, against a bound of 1 s). So
/// the search is first run to its end with no stop, and timed: the corpus grows until it lasts twice the bound on
/// this machine, at its pace of the moment (ROADMAP 13.0.49).
///
/// The stated times: the answer comes no sooner than the bound (measured: 3 ms after it), and before the middle of
/// the time between the bound and the search's own end. A search that is not cut is answered `PERSIA_CLOSED` too,
/// at its end, by a node that is closing by then: only the time tells the two apart (found by a mutation in part
/// 41: a bound that cuts nothing passed this test). An answer later than that, or OK, is a machine that stalled or
/// a search that was not cut, and the round is run again: three such rounds fail, as do five corpora of which none
/// lasted long enough.
///
/// Some seconds of real time, by design: the bound is a timer.
#[test]
fn a_search_running_at_the_bound_is_cut_there() {
    let bound = Duration::from_secs(1);
    let mut documents = 2_500;
    let mut seen = Vec::new();
    let (mut grown, mut not_cut) = (0, 0);
    while grown < 5 && not_cut < 3 {
        let context = format!("a search at the bound, {documents} documents");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let mut server = started_with(&path, &["--shutdown-timeout", "1"], &context);
        a_collection_to_search(&server, documents, &context);
        let runtime = support::Runtime::new();
        let mut client = runtime.client(server.addr);
        let request = proto::SearchRequest {
            collection: "notes".to_owned(),
            request_json: searched_at_length(),
            min_seq: 0,
        };
        let began = Instant::now();
        runtime
            .within(LIMIT, client.search(request.clone()))
            .unwrap_or_else(|status| panic!("{context}: {status:?}"));
        let alone = began.elapsed();
        if alone < bound * 2 {
            seen.push(format!("{documents} documents: {alone:?} alone"));
            grown += 1;
            documents *= growth(alone, bound * 5 / 2);
            continue;
        }
        let cut_before = bound + alone.saturating_sub(bound) / 2;
        let search = runtime.spawn(async move {
            let answer = client.search(request).await;
            (answer.map(|_| ()), Instant::now())
        });
        // The runtime has one thread, this one: the spawned call is sent only while it is driven.
        runtime.block_on(async { tokio::time::sleep(Duration::from_millis(100)).await });
        let signalled = Instant::now();
        server.signal("-TERM");
        let (answer, read) = runtime.within(LIMIT, search).unwrap();
        let read_after = read.saturating_duration_since(signalled);
        // As in `a_commit_under_a_stop`: a connection that nothing drives would hold the exit.
        drop(runtime);
        let exit = server.exit();
        let exited_after = signalled.elapsed();
        let log = server.log();
        println!(
            "in flight: {context}: the search, {alone:?} alone, read {:?} {read_after:?} after the signal; exit \
             {:?} after {exited_after:?}",
            answer.as_ref().map_err(error_code),
            exit.code()
        );
        assert_eq!(exit.code(), Some(0), "{context}: {log}");
        assert!(!log.contains("panicked"), "{context}: {log}");
        let status = match answer {
            Err(status) if read_after < cut_before => status,
            other => {
                let read = other.map_err(|status| format!("{status:?}"));
                seen.push(format!(
                    "{documents} documents: {alone:?} alone, {read:?} {read_after:?} after the signal"
                ));
                not_cut += 1;
                continue;
            }
        };
        assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
        assert_eq!(
            error_code(&status),
            Some("PERSIA_CLOSED"),
            "{context}: {status:?}"
        );
        assert!(
            read_after >= bound,
            "{context}: a call in flight was refused {read_after:?} after the signal, before the bound"
        );
        assert_cut_at_one_second(exit, exited_after, &log, &context);
        assert_the_put_is_kept(&path, documents, &context);
        return;
    }
    panic!("no search that ran at the bound was cut there: {seen:#?}");
}

/// What the server logs when the stop closes the database.
pub(super) const CLOSING: &str = "stopping: closing the database";

/// `kill -9` during the close's final commit, on the binary (SPEC §8.6, §14; ROADMAP 13.0.48, its second half):
/// the server holds a `Put` of 4 000 documents that was answered and that no call committed, SIGTERM starts the
/// stop with no call in flight, and SIGKILL comes a drawn moment after the server logged that it closes the
/// database, while the final commit writes those documents (some hundreds of milliseconds of work; the kill comes
/// within 100 ms). After a restart the file verifies and every document of the answered `Put` is there.
///
/// A round whose server had exited before the kill says nothing, and is printed as such; at least one round's
/// kill must land in the close.
#[test]
fn a_kill_during_the_final_commit_loses_nothing_answered() {
    let seed = seed();
    let rounds = count("PERSIA_SYSTEM_KILLED_CLOSE_ROUNDS", 3);
    let documents = 4_000;
    let mut killed = 0;
    for round in 0..rounds {
        let context = format!("a kill during the final commit: seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x4816_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let mut server = started_with(&path, &[], &context);
        a_collection_to_search(&server, documents, &context);

        server.signal("-TERM");
        let signalled = Instant::now();
        while !server.log().contains(CLOSING) {
            assert!(
                signalled.elapsed() < LIMIT,
                "{context}: the close did not begin: {}",
                server.log()
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        let wait = Duration::from_millis(rng.below(100));
        std::thread::sleep(wait);
        // The kill of a process that has ended already changes nothing, and fails or not as the system likes.
        let _ = server.process.child.kill();
        let exit = server.process.child.wait().unwrap();
        server.process.read_to_the_end();
        let log = server.log();
        assert!(!log.contains("panicked"), "{context}: {log}");
        let ended = match (exit.signal(), exit.code()) {
            // In the close: the server had logged that it closes the database, and never that it stopped.
            (Some(9), _) if log.contains(CLOSING) && !log.contains("stopped") => {
                killed += 1;
                "killed in the close"
            }
            (Some(9), _) => "killed after the close had ended",
            (None, Some(0)) => "exited 0 before the kill",
            _ => panic!("{context}: the server ended with {exit}: {log}"),
        };
        assert_the_put_is_kept(&path, documents, &context);
        println!("in flight: {context}: {ended}, {wait:?} after the close began; the put is kept");
    }
    assert!(
        killed > 0,
        "no kill landed in the close in {rounds} rounds: seed {seed}"
    );
}
