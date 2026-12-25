//! A kill in the middle of acknowledged work (SPEC §8.6, §12.2): `kill -9` while clients create, drop, commit and
//! list; then the database opens again, has every collection whose create was answered, none whose drop was
//! answered, no collection nobody asked for, and a commit no older than any a response named.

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

/// What the answers so far say the database holds.
#[derive(Debug, Default)]
struct Model {
    names: BTreeMap<String, Known>,
    /// The largest `manifest_seq` any response carried.
    newest: u64,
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
}

/// One client: calls until the server stops answering. Each client creates and drops only names of its own,
/// so the model needs no order between clients.
async fn client(
    addr: SocketAddr,
    mut rng: Rng,
    prefix: String,
    model: Arc<Mutex<Model>>,
    answers: Arc<AtomicUsize>,
    context: String,
) {
    // The kill may come before the connection.
    let Ok(mut client) = connect(addr).await else {
        return;
    };
    let mut mine: Vec<String> = Vec::new();
    let mut last = 0;
    for n in 0_u64.. {
        let seq = match rng.below(10) {
            0..=4 => {
                let name = format!("{prefix}n{n}");
                model
                    .lock()
                    .unwrap()
                    .names
                    .insert(name.clone(), Known::InDoubt);
                match client.create_collection(named(&name)).await {
                    Ok(created) => {
                        model
                            .lock()
                            .unwrap()
                            .names
                            .insert(name.clone(), Known::Present);
                        mine.push(name);
                        created.into_inner().manifest_seq
                    }
                    Err(status) => return gone(&status, &context),
                }
            }
            5 | 6 if !mine.is_empty() => {
                let at = usize::try_from(rng.below(mine.len() as u64)).unwrap();
                let name = mine.swap_remove(at);
                model
                    .lock()
                    .unwrap()
                    .names
                    .insert(name.clone(), Known::InDoubt);
                match client.drop_collection(dropping(&name)).await {
                    Ok(dropped) => {
                        model.lock().unwrap().names.insert(name, Known::Absent);
                        dropped.into_inner().manifest_seq
                    }
                    Err(status) => return gone(&status, &context),
                }
            }
            7 => match client.list_collections(listing(last)).await {
                Ok(listed) => {
                    let listed = listed.into_inner();
                    assert_sorted_and_unique(&listed.names, &context);
                    for name in &mine {
                        assert!(
                            listed.names.contains(name),
                            "{context}: {name:?} was created and is not listed: {:?}",
                            listed.names
                        );
                    }
                    listed.manifest_seq
                }
                Err(status) => return gone(&status, &context),
            },
            8 => match client.stats(proto::StatsRequest {}).await {
                Ok(stats) => stats.into_inner().manifest_seq,
                Err(status) => return gone(&status, &context),
            },
            _ => match client.commit(proto::CommitRequest {}).await {
                Ok(committed) => committed.into_inner().manifest_seq,
                Err(status) => return gone(&status, &context),
            },
        };
        assert!(
            seq >= last,
            "{context}: manifest_seq went back from {last} to {seq}"
        );
        last = seq;
        model.lock().unwrap().seen(seq);
        answers.fetch_add(1, Ordering::SeqCst);
    }
}

/// The call that found the server gone. No call of this scenario is one the service refuses, so a status the
/// service made is a failure.
fn gone(status: &Status, context: &str) {
    assert!(
        !answered(status),
        "{context}: the service refused a call: {status:?}"
    );
}

/// The listing and the seq of a server that just started, through one connection that is closed again.
fn listed(server: &Server, context: &str) -> (Vec<String>, u64) {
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
    (listed.names, listed.manifest_seq)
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
    let (mut answered_calls, mut killed_while_starting) = (0, 0);

    for round in 0..rounds {
        let context = format!("seed {seed}, round {round}");
        let mut rng = Rng::new(seed, round);

        // The second round and one in five of the later ones kill the server while it starts: during the open, its
        // recovery of what the last kill left, or just after (nothing says which; the delay is drawn). Nothing was
        // answered, so the model does not move. The second round is one whatever the seed draws, so the short loop
        // has one too.
        if round == 1 || (round > 1 && rng.below(5) == 0) {
            killed_while_starting += 1;
            let (mut starting, _listening) = Process::spawn(command(&path));
            std::thread::sleep(Duration::from_micros(rng.below(10_000)));
            starting.kill();
            verify(&path, &context);
            continue;
        }

        let server = Server::start(&path, &context);
        let (names, seq) = listed(&server, &context);
        model.lock().unwrap().check(&names, seq, &context);

        let answers = Arc::new(AtomicUsize::new(0));
        let clients: Vec<_> = (0..4_u64)
            .map(|n| {
                runtime.spawn(client(
                    server.addr,
                    Rng::new(seed, (round << 8) | (n + 1)),
                    format!("r{round}c{n}"),
                    Arc::clone(&model),
                    Arc::clone(&answers),
                    context.clone(),
                ))
            })
            .collect();

        // The kill: after a drawn number of answers and a drawn delay, with calls in flight.
        let target = usize::try_from(rng.below(40)).unwrap();
        let delay = Duration::from_micros(rng.below(3_000));
        let started = Instant::now();
        while answers.load(Ordering::SeqCst) < target {
            assert!(
                started.elapsed() < LIMIT,
                "{context}: the clients got no answers"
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
        answered_calls += answers.load(Ordering::SeqCst);
        verify(&path, &context);
    }

    // What the last kill left: served again, stopped cleanly, and opened by the embedded API as a writer.
    let context = format!("seed {seed}, after {rounds} rounds");
    let server = Server::start(&path, &context);
    let (names, seq) = listed(&server, &context);
    model.lock().unwrap().check(&names, seq, &context);
    server.stop_cleanly(&context);
    verify(&path, &context);
    let db = Db::open(&path).unwrap();
    assert_eq!(db.collection_names().unwrap(), names, "{context}");
    assert!(db.committed_seq().unwrap() >= seq, "{context}");
    db.close().unwrap();
    let model = model.lock().unwrap();
    println!(
        "crash loop: seed {seed}, {rounds} rounds ({killed_while_starting} killed while starting), {answered_calls} \
         answered calls, {} names, {} present, manifest_seq {seq}",
        model.names.len(),
        names.len()
    );
}
