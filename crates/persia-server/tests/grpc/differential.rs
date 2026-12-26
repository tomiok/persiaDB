//! The served calls against the embedded API (ROADMAP 13.0.5; SPEC §12.2): one seeded sequence of `Put` streams,
//! `Delete`, `Get` and `Commit`, applied to a served database and to an embedded one of its own. Each call must
//! answer as the embedded call does: whether it succeeds, the embedded code's name, its message, the count of a
//! failed `Put`, and the text `Get` returns, byte for byte.
//!
//! The embedded side applies a stream as SPEC §12.2 says the server does: message by message, each as one
//! `put_batch_json`, stopping at the first failure. `manifest_seq` is not compared: the two databases commit when
//! their own memtables say so.
//!
//! The sequence is drawn from [`Rng`], seeded by [`seed`] (`PERSIA_SYSTEM_SEED=<n>` replays a run), and every
//! assertion names the seed and the operation.

use tonic::Status;

use super::documents::{delete, get};
use super::errors::{ERROR_CODE, text};
use super::put::{TITLED, put, put_count, start_two};
use super::support::{Rng, seed};
use super::*;

/// How many ids the documents share: few, so that puts replace and deletes find something.
const IDS: u64 = 24;

/// One call, as both sides get it.
#[derive(Debug)]
enum Operation {
    Put(Vec<proto::PutRequest>),
    Delete {
        collection: &'static str,
        id: String,
    },
    Get {
        collection: &'static str,
        id: String,
    },
    Commit,
}

/// What of a failure is compared: the embedded code's name, the message, and the count of a `Put`.
#[derive(Debug, PartialEq, Eq)]
struct Refusal {
    code: Option<String>,
    message: String,
    count: Option<String>,
}

/// What a call answered: the text of a `Get` (no text for a document that is not there, and for every other
/// call), or its refusal.
type Answer = Result<Option<String>, Refusal>;

fn refused(status: &Status) -> Refusal {
    Refusal {
        code: text(status.metadata(), ERROR_CODE).map(str::to_owned),
        message: status.message().to_owned(),
        count: put_count(status).map(str::to_owned),
    }
}

/// The refusal the server makes of an embedded error whose code a request causes: the code's name and the
/// embedded message, and for a `Put` the documents of the messages put before it.
fn embedded_refusal(err: &persia::Error, count: Option<u64>) -> Refusal {
    Refusal {
        code: Some(err.code().as_str().to_owned()),
        message: err.message().to_owned(),
        count: count.map(|count| count.to_string()),
    }
}

/// The collection a call names: one of the two that exist, or once in twenty one that does not.
fn collection(rng: &mut Rng) -> &'static str {
    match rng.below(20) {
        0..10 => "notes",
        10..19 => "other",
        _ => "absent",
    }
}

fn id(rng: &mut Rng) -> String {
    match rng.below(40) {
        0 => String::new(),
        1 => "i".repeat(513),
        _ => format!("d{}", rng.below(IDS)),
    }
}

/// A document's JSON text: most often valid, with an id of the shared ones.
fn document(rng: &mut Rng) -> String {
    let id = format!("d{}", rng.below(IDS));
    match rng.below(32) {
        0 => "not json".to_owned(),
        1 => format!(r#"{{"id": "{id}", "nope": 1}}"#),
        2 => format!(r#"{{"id": "{id}", "title": 7}}"#),
        3 => r#"{"id": "", "title": "no id"}"#.to_owned(),
        _ => format!(r#"{{"id": "{id}", "title": "t{}"}}"#, rng.below(1000)),
    }
}

fn operation(rng: &mut Rng) -> Operation {
    match rng.below(10) {
        0..4 => {
            let messages = (0..=rng.below(3))
                .map(|_| {
                    // A message with no document, once in sixteen.
                    let documents = match rng.below(16) {
                        0 => 0,
                        drawn => 1 + drawn % 4,
                    };
                    proto::PutRequest {
                        collection: collection(rng).to_owned(),
                        documents_json: (0..documents).map(|_| document(rng)).collect(),
                    }
                })
                .collect();
            Operation::Put(messages)
        }
        4..6 => Operation::Delete {
            collection: collection(rng),
            id: id(rng),
        },
        6..9 => Operation::Get {
            collection: collection(rng),
            id: id(rng),
        },
        _ => Operation::Commit,
    }
}

/// The operation on the embedded database, as the server is to apply it.
fn embedded(db: &Db, operation: &Operation) -> Answer {
    match operation {
        Operation::Put(messages) => {
            let mut count = 0;
            for message in messages {
                if message.documents_json.is_empty() {
                    // The server's own refusal: the embedded `put_batch_json` takes no document, and puts none.
                    return Err(Refusal {
                        code: Some("PERSIA_INVALID_ARGUMENT".to_owned()),
                        message: "a Put message holds no document".to_owned(),
                        count: Some(count.to_string()),
                    });
                }
                db.collection(&message.collection)
                    .and_then(|collection| collection.put_batch_json(&message.documents_json))
                    .map_err(|err| embedded_refusal(&err, Some(count)))?;
                count += u64::try_from(message.documents_json.len()).unwrap();
            }
            Ok(None)
        }
        Operation::Delete { collection, id } => db
            .collection(collection)
            .and_then(|collection| collection.delete(id))
            .map(|()| None)
            .map_err(|err| embedded_refusal(&err, None)),
        Operation::Get { collection, id } => db
            .collection(collection)
            .and_then(|collection| collection.get_json(id))
            .map_err(|err| embedded_refusal(&err, None)),
        Operation::Commit => db
            .commit()
            .map(|()| None)
            .map_err(|err| embedded_refusal(&err, None)),
    }
}

/// The operation as a call to the server.
fn called(served: &Served, client: &mut Client, operation: &Operation) -> Answer {
    match operation {
        Operation::Put(messages) => put(served, client, messages.clone()).map(|_| None),
        Operation::Delete { collection, id } => {
            delete(served, client, collection, id).map(|_| None)
        }
        Operation::Get { collection, id } => {
            get(served, client, collection, id, 0).map(|got| got.document_json)
        }
        Operation::Commit => served
            .runtime
            .block_on(client.commit(proto::CommitRequest {}))
            .map(|_| None),
    }
    .map_err(|status| refused(&status))
}

#[test]
fn the_calls_answer_as_the_embedded_api_does() {
    let operations = if cfg!(feature = "slow") { 5000 } else { 300 };
    let seed = seed();
    let mut rng = Rng::new(seed, 0xD1FF);

    let (served, _other) = start_two();
    let mut client = served.client();
    // The embedded database, with the same collections made in the same order.
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    db.create_collection_json(TITLED).unwrap();
    db.create_collection_json(&TITLED.replace("notes", "other"))
        .unwrap();

    let (mut succeeded, mut failed) = (0, 0);
    for n in 0..operations {
        let operation = operation(&mut rng);
        let context = format!("seed {seed}, operation {n}: {operation:?}");
        let expected = embedded(&db, &operation);
        // A longer message would be cut by the server (1024 bytes): none here is.
        if let Err(refusal) = &expected {
            assert!(refusal.message.len() <= 1024, "{context}: {refusal:?}");
            failed += 1;
        } else {
            succeeded += 1;
        }
        let answered = called(&served, &mut client, &operation);
        assert_eq!(answered, expected, "{context}");
    }
    // The sequence held both: calls that succeed and calls that are refused.
    assert!(
        succeeded > operations / 4 && failed > operations / 20,
        "seed {seed}: {succeeded} succeeded, {failed} failed"
    );

    // At the end, every id of both collections, from both.
    for collection in ["notes", "other"] {
        let handle = db.collection(collection).unwrap();
        let mut found = 0;
        for n in 0..IDS {
            let id = format!("d{n}");
            let expected = handle.get_json(&id).unwrap();
            found += usize::from(expected.is_some());
            let got = get(&served, &mut client, collection, &id, 0).unwrap();
            assert_eq!(
                got.document_json, expected,
                "seed {seed}, at the end: {collection} {id}"
            );
        }
        assert!(
            found > 0,
            "seed {seed}: {collection} holds no document at the end"
        );
    }

    db.close().unwrap();
    drop(client);
    served.stop();
    println!(
        "differential: seed {seed}, {operations} operations: {succeeded} succeeded, {failed} failed"
    );
}
