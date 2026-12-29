//! The stop's bound, over the channel (SPEC §14; ROADMAP 13.0.20): when its timer starts. What the bound does to
//! the database is in the unit tests of `src/lib.rs`, which reach the node and can leave a peer that never ends.

use super::*;

/// The bound counts from the stop, not from the start of the serving: under a bound that passes at once, a server
/// that nobody told to stop goes on serving.
///
/// A zero bound is a timer of about a millisecond and orders nothing, so nothing is asserted after the stop but
/// that `serve` returns: with the client gone, the stop ends with or without its bound.
#[test]
fn the_bound_counts_from_the_stop() {
    let served = Served::start_bounded(OpenOptions::new(), Duration::ZERO);
    let mut client = served.client();
    let seq = served.stats(&mut client).manifest_seq;
    // A timer started with the serving would have passed long before these end, and closed the database.
    for round in 0..200 {
        assert_eq!(served.commit(&mut client), seq, "round {round}");
    }
    assert!(
        !served.serving.is_finished(),
        "the serving ended with no stop"
    );

    drop(client);
    served.stop();
}

/// The value of the metadata key `key` of a status the service made.
fn key<'a>(status: &'a tonic::Status, key: &str) -> Option<&'a str> {
    status
        .metadata()
        .get(key)
        .and_then(|value| value.to_str().ok())
}

/// `status` is the server's answer to a call that the stop ended (SPEC §14): `UNAVAILABLE` as `PERSIA_CLOSED`,
/// with a request id, and off the wire: a status the client's own transport made has the error as its source.
#[track_caller]
fn assert_closed_by_the_service(status: &tonic::Status, context: &str) {
    assert_eq!(status.code(), Code::Unavailable, "{context}: {status:?}");
    assert_eq!(
        key(status, "persia-error-code"),
        Some("PERSIA_CLOSED"),
        "{context}: {status:?}"
    );
    assert!(
        key(status, "x-request-id").is_some(),
        "{context}: {status:?}"
    );
    assert!(
        std::error::Error::source(status).is_none(),
        "{context}: a status of the client's transport: {status:?}"
    );
}

/// A job that holds the one thread of the database's pool until it is released: the put of the document `held`
/// with a blob whose reader waits. Returns once the thread is reading it.
fn hold(served: &Served) -> (mpsc::Sender<()>, persia::JobFuture<persia::BlobRef>) {
    let (started, reading) = mpsc::channel();
    let (release, released) = mpsc::channel();
    let reader = Held {
        started: Some(started),
        released,
    };
    let held = served
        .notes
        .put_with_blob(Document::new("held"), reader, PutBlobOptions::new());
    reading.recv_timeout(LIMIT).unwrap();
    (release, held)
}

/// ROADMAP 13.0.10's [T] (SPEC §14): a call left at the stop bound is answered `UNAVAILABLE` with `PERSIA_CLOSED`,
/// by the server, in every run of a repeated test: never a connection that closes with no status.
///
/// The calls are a `Search` and a `Get` whose jobs wait behind a job that holds the pool's one thread, so they are
/// open at any bound. The bound is 20 ms. They are answered while that job still holds the thread, and the close
/// waits for the job: a write that is running runs to its end, and its document is in the final commit. This test
/// does not tell the bound's answer from the close's, which refuses a job it finds queued with the same status: the
/// unit tests of the request-id service do, and those of the stop with a peer whose call has no job (`src/lib.rs`).
#[test]
fn a_read_left_at_the_bound_is_answered_closed_in_every_run() {
    let rounds = if cfg!(feature = "slow") { 200 } else { 20 };
    for round in 0..rounds {
        let context = format!("round {round}");
        let served = Served::start_bounded(
            OpenOptions::new().async_threads(1),
            Duration::from_millis(20),
        );
        let rt = &served.runtime;
        let mut client = served.client();
        let before = served.stats(&mut client).manifest_seq;
        let (release, held) = hold(&served);

        let (mut searching, mut getting) = (client.clone(), client.clone());
        let search = rt.spawn(async move {
            let request = proto::SearchRequest {
                collection: "notes".to_owned(),
                request_json: r#"{"relax": false}"#.to_owned(),
                min_seq: 0,
            };
            searching.search(request).await
        });
        let get = rt.spawn(async move {
            let request = proto::GetRequest {
                collection: "notes".to_owned(),
                id: "held".to_owned(),
                min_seq: 0,
            };
            getting.get(request).await
        });
        // `Stats` queues no job. Its answers show that the server has read what this connection sent before
        // them, and started both calls.
        for _ in 0..3 {
            assert_eq!(served.stats(&mut client).manifest_seq, before, "{context}");
        }
        assert!(!search.is_finished() && !get.is_finished(), "{context}");

        served.stop.send(()).unwrap();
        let searched = rt.within(LIMIT, search).unwrap().map(|_| ());
        let got = rt.within(LIMIT, get).unwrap().map(|_| ());
        for (call, answer) in [("Search", searched), ("Get", got)] {
            let status = answer.expect_err("a read behind a held job has no answer of its own");
            assert_closed_by_the_service(&status, &format!("{context}: {call}"));
        }
        assert!(
            !served.serving.is_finished(),
            "{context}: the close did not wait for the job that is running"
        );

        release.send(()).unwrap();
        drop(client);
        rt.within(LIMIT, served.serving).unwrap().unwrap();
        rt.within(LIMIT, held).unwrap();
        let found = on_disk(&served.path);
        assert!(found.committed_seq().unwrap() > before, "{context}");
        let kept = found.collection("notes").unwrap().get("held").unwrap();
        assert!(
            kept.is_some(),
            "{context}: the write that was running is lost"
        );
    }
}

/// SPEC §14 (ROADMAP 13.0.10): the stop tells the transport only once no call is in flight, so a call that a
/// client starts during the stop, on a connection that a call in flight holds open, reaches the service: a read is
/// served, and a write is refused by the service, with its keys. A transport that was told at the signal had sent
/// that connection its `GOAWAY`, and the client's library then failed the next call itself (`CANCELLED`, "operation
/// was canceled", with no key).
///
/// The call in flight is a `Commit` whose job waits behind a job that holds the pool's one thread; it was queued
/// before the stop, so it runs once the thread is free, and is answered.
#[test]
fn a_call_started_during_the_stop_beside_a_call_in_flight_reaches_the_service() {
    let rounds = if cfg!(feature = "slow") { 100 } else { 10 };
    for round in 0..rounds {
        let context = format!("round {round}");
        let served = Served::start(OpenOptions::new().async_threads(1));
        let rt = &served.runtime;
        let mut client = served.client();
        let before = served.stats(&mut client).manifest_seq;
        let (release, held) = hold(&served);
        let mut committing = client.clone();
        let commit = rt.spawn(async move { committing.commit(proto::CommitRequest {}).await });
        for _ in 0..3 {
            assert_eq!(served.stats(&mut client).manifest_seq, before, "{context}");
        }

        served.stop.send(()).unwrap();
        // The stop has begun once the listener is closed.
        let refused = (0..1000).any(|_| rt.connect(served.addr).is_err());
        assert!(refused, "{context}: the server still accepts connections");
        for call in 0..5 {
            let context = format!("{context}, call {call}");
            let read = rt.block_on(client.stats(proto::StatsRequest {}));
            let read = read.unwrap_or_else(|status| panic!("{context}: a read: {status:?}"));
            assert_eq!(read.into_inner().manifest_seq, before, "{context}");
            let refused = rt
                .block_on(client.commit(proto::CommitRequest {}))
                .expect_err("a write during the stop");
            assert_closed_by_the_service(&refused, &context);
        }
        assert!(
            !commit.is_finished(),
            "{context}: the call is still in flight"
        );

        release.send(()).unwrap();
        let committed = rt.within(LIMIT, commit).unwrap();
        let committed = committed.unwrap_or_else(|status| panic!("{context}: {status:?}"));
        assert!(committed.into_inner().manifest_seq > before, "{context}");
        drop(client);
        rt.within(LIMIT, served.serving).unwrap().unwrap();
        rt.within(LIMIT, held).unwrap();
    }
}
