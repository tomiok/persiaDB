//! SIGTERM under load (SPEC §14): clients call in a loop when the signal comes. The server ends the calls in
//! flight, refuses the rest, closes the database and exits 0; what it answered is in the file.

use super::*;

/// How a client's loop ended.
#[derive(Debug)]
struct Ended {
    /// The names whose create was answered.
    created: Vec<String>,
    /// The create that was refused or lost, if the last call was one.
    in_doubt: Option<String>,
    newest: u64,
    /// The status of the last call.
    status: Status,
}

/// One client: a create, a commit, a listing, and again, until a call fails. The connection is closed then, with
/// the client: the stop waits for it.
async fn client(addr: SocketAddr, me: u64, answers: Arc<AtomicUsize>) -> Ended {
    let mut client = connect(addr).await.unwrap();
    let mut created = Vec::new();
    let mut newest = 0;
    let mut n = 0_u64;
    loop {
        let name = format!("c{me}n{n}");
        let is_create = n.is_multiple_of(3);
        let answer = match n % 3 {
            0 => client
                .create_collection(named(&name))
                .await
                .map(|created| created.into_inner().manifest_seq),
            1 => client
                .commit(proto::CommitRequest {})
                .await
                .map(|committed| committed.into_inner().manifest_seq),
            _ => client
                .list_collections(listing(newest))
                .await
                .map(|listed| listed.into_inner().manifest_seq),
        };
        let seq = match answer {
            Ok(seq) => seq,
            Err(status) => {
                return Ended {
                    created,
                    in_doubt: is_create.then_some(name),
                    newest,
                    status,
                };
            }
        };
        assert!(
            seq >= newest,
            "client {me}: manifest_seq went back from {newest} to {seq}"
        );
        newest = seq;
        if is_create {
            created.push(name);
        }
        answers.fetch_add(1, Ordering::SeqCst);
        n += 1;
    }
}

/// What the clients of one round were told, together.
#[derive(Debug, Default)]
struct Told {
    acknowledged: BTreeSet<String>,
    in_doubt: BTreeSet<String>,
    newest: u64,
    /// How each client's last call ended, for the report.
    endings: Vec<String>,
}

impl Told {
    /// Adds one client's ending. Today every failure a client sees here is the transport's, which carries nothing
    /// of the server's (SPEC §12.2 "Errors": the database closes after the last connection). The other branch is
    /// the rule for when ROADMAP 13.0.10 or 13.0.20 let a call reach a stopping service: it may refuse a call only
    /// because it is stopping (`UNAVAILABLE` as `PERSIA_CLOSED`), and any other failure of its own fails the test.
    fn add(&mut self, ended: Ended, context: &str) {
        let status = &ended.status;
        if answered(status) {
            assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
            assert_eq!(
                error_code(status),
                Some("PERSIA_CLOSED"),
                "{context}: {status:?}"
            );
            self.endings.push("PERSIA_CLOSED".to_owned());
        } else {
            assert_eq!(error_code(status), None, "{context}: {status:?}");
            let ending = format!("transport {:?} ({})", status.code(), status.message());
            self.endings.push(ending);
        }
        self.acknowledged.extend(ended.created);
        self.in_doubt.extend(ended.in_doubt);
        self.newest = self.newest.max(ended.newest);
    }

    /// The file after the exit: the lock is released, and the final commit holds every answered create and
    /// nothing nobody asked for. Returns how many creates that were not answered are there all the same.
    fn assert_kept(&self, path: &Path, context: &str) -> usize {
        verify(path, context);
        let db = Db::open(path).unwrap_or_else(|err| panic!("{context}: {err}"));
        let names: BTreeSet<String> = db.collection_names().unwrap().into_iter().collect();
        assert!(db.committed_seq().unwrap() >= self.newest, "{context}");
        db.close().unwrap();
        for name in &self.acknowledged {
            assert!(
                names.contains(name),
                "{context}: lost {name:?}, whose create was answered"
            );
        }
        for name in names.difference(&self.acknowledged) {
            assert!(
                self.in_doubt.contains(name),
                "{context}: a collection nobody created: {name:?}"
            );
        }
        names.difference(&self.acknowledged).count()
    }
}

#[test]
fn sigterm_under_load_exits_zero_and_keeps_what_was_answered() {
    let default = if cfg!(feature = "slow") { 60 } else { 3 };
    let rounds = count("PERSIA_SYSTEM_STOP_ROUNDS", default);
    let seed = seed();
    let runtime = clients_runtime();
    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let mut rng = Rng::new(seed, 0x570F_0000 | round);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.persia");
        let mut server = Server::start(&path, &context);
        let answers = Arc::new(AtomicUsize::new(0));
        let clients: Vec<_> = (0..4_u64)
            .map(|me| runtime.spawn(client(server.addr, me, Arc::clone(&answers))))
            .collect();

        // The signal: after a drawn number of answers and a drawn delay, with calls in flight.
        let target = usize::try_from(10 + rng.below(40)).unwrap();
        let started = Instant::now();
        while answers.load(Ordering::SeqCst) < target {
            assert!(
                started.elapsed() < LIMIT,
                "{context}: the clients got no answers"
            );
            std::thread::sleep(Duration::from_micros(200));
        }
        std::thread::sleep(Duration::from_micros(rng.below(2_000)));
        let signalled = Instant::now();
        server.signal("-TERM");
        let exit = server.exit();
        let took = signalled.elapsed();
        let log = server.log();
        assert_eq!(exit.code(), Some(0), "{context}: {log}");
        assert!(
            log.contains("SIGTERM") && log.contains("stopped"),
            "{context}: {log}"
        );
        assert!(!log.contains("panicked"), "{context}: {log}");

        let mut told = Told::default();
        for client in clients {
            let ended = runtime
                .block_on(async { tokio::time::timeout(LIMIT, client).await })
                .unwrap_or_else(|_| panic!("{context}: a client did not see the stop"))
                .unwrap_or_else(|panic| panic!("{context}: a client failed: {panic}"));
            told.add(ended, &context);
        }
        let applied = told.assert_kept(&path, &context);
        println!(
            "stop: {context}: exit 0 in {took:?} after {} answers, {} creates answered, {} in doubt \
             ({applied} applied), endings {:?}",
            answers.load(Ordering::SeqCst),
            told.acknowledged.len(),
            told.in_doubt.len(),
            told.endings,
        );
    }
}
