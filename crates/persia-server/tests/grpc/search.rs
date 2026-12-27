//! `Search` over the channel (SPEC §12.2; ROADMAP 13.0.6): the embedded `search_json` of a collection, validated by
//! the embedded API alone, its response the text `SearchResponse::to_json` writes, sent unchanged.
//!
//! What the server must answer is taken from the embedded API on the *served* database's own handle (`Served`
//! keeps one), with no write between the two searches: a hit's cursor holds its snapshot's seq and its memtable
//! view's version (SPEC §7.4), so a second database would write another text for the same documents. The fields of
//! a response are read through `serde_json`, a dev-dependency of the crate: the server never parses the text, and the
//! crate has no direct JSON dependency outside its tests. `serde_json`'s `Value` sorts an object's keys, so the tests that
//! check the order of a response's keys read it from the response's text ([`keys_as_written`]).
//!
//! A search that relaxes has a time budget, 50 ms by default, that truncates its page when it passes (SPEC §7.6).
//! Every request here either does not relax (`"relax": false`) or sets the largest budget (`RELAXED`, 60 s, the
//! tests' own limit for a wait), so no page depends on the machine's load.
//!
//! `Served` turns the background commits off (the idle flush and the commit interval), and no test here leaves
//! what the other background work starts at: a merge takes eight segments of one tier or a segment with deleted
//! documents (SPEC §8.5), where the test that commits most, the cursor test, leaves two segments and deletes
//! nothing. So nothing but a test's own writes and commits moves a snapshot.

use serde_json::{Value, json};
use tonic::Status;

use super::documents::assert_refused;
use super::errors::{ERROR_CODE, is_generated, request_id, text};
use super::put::{TITLED, batch, put};
use super::support::{key_offset, keys_as_written, parsed};
use super::*;

/// A `notes` collection to search: a text field, a keyword to filter and count by, a number to sort by.
const SEARCHED: &str = concat!(
    r#"{"name": "notes", "fields": {"title": {"type": "text", "stored": true}, "#,
    r#""brand": {"type": "keyword", "facet": true, "stored": true}, "#,
    r#""rank": {"type": "i64", "stored": true}}}"#
);

/// The `relax` of a request that relaxes: the collection's settings with the largest budget (SPEC §7.6).
const RELAXED: &str = r#"{"budget_ms": 60000}"#;

/// `Search` of `collection` with the request `request_json`, from a commit at least `min_seq`.
fn search(
    served: &Served,
    client: &mut Client,
    collection: &str,
    request_json: &str,
    min_seq: u64,
) -> Result<proto::SearchResponse, Status> {
    let request = proto::SearchRequest {
        collection: collection.to_owned(),
        request_json: request_json.to_owned(),
        min_seq,
    };
    served
        .runtime
        .block_on(client.search(request))
        .map(tonic::Response::into_inner)
}

/// The text the embedded API writes for `request_json` on the served database's own handle: `search_json`, then
/// `to_json`, the two calls `search_json_text` is made of.
fn embedded(served: &Served, collection: &AsyncCollection, request_json: &str) -> String {
    served
        .runtime
        .block_on(collection.search_json(request_json))
        .unwrap()
        .to_json()
        .unwrap()
}

/// The error the embedded API gives `request_json` on the served database's own handle.
fn embedded_refusal(
    served: &Served,
    collection: &AsyncCollection,
    request_json: &str,
) -> persia::Error {
    served
        .runtime
        .block_on(collection.search_json(request_json))
        .unwrap_err()
}

/// The ids of a response's hits, in their order.
fn ids(response: &Value) -> Vec<&str> {
    let hits = response.get("hits").unwrap().as_array().unwrap();
    hits.iter()
        .map(|hit| {
            let document = hit.get("document").unwrap();
            document.get("id").unwrap().as_str().unwrap()
        })
        .collect()
}

/// The cursor of a response's last hit: where the next page starts (SPEC §7.4).
fn last_cursor(response: &Value) -> String {
    let hits = response.get("hits").unwrap().as_array().unwrap();
    let cursor = hits.last().unwrap().get("cursor").unwrap();
    cursor.as_str().unwrap().to_owned()
}

/// Documents `first..last` of the searched collection: every title holds "red shoe", every third brand is `acme`.
fn documents(first: usize, last: usize) -> Vec<String> {
    (first..last)
        .map(|n| {
            let brand = if n % 3 == 0 { "acme" } else { "zeta" };
            format!(
                r#"{{"id": "d{n:03}", "title": "red shoe number {n}", "brand": "{brand}", "rank": {n}}}"#
            )
        })
        .collect()
}

/// A server over a new database with the collections `notes` and `other`, both of the schema [`SEARCHED`], and a
/// handle on `other` taken as `Served` takes its handle on `notes`: before the database went to the server.
fn start_two_searched() -> (Served, AsyncCollection) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let runtime = Runtime::new();
    let options = OpenOptions::new().idle_flush(NEVER).commit_interval(NEVER);
    let db = runtime
        .block_on(AsyncDb::open_with(options, &path))
        .unwrap();
    let notes = runtime
        .block_on(db.create_collection_json(SEARCHED))
        .unwrap();
    let other = runtime
        .block_on(db.create_collection_json(SEARCHED.replace("notes", "other")))
        .unwrap();
    assert_eq!(other.name(), "other");
    let served = Served::serve(runtime, db, notes, dir, path, Duration::MAX);
    (served, other)
}

/// A server whose `notes` collection is [`SEARCHED`], with 25 documents committed (one segment) and 6 more put and
/// not committed (the memtable), all through `Put` and `Commit` over the channel.
fn start_searched() -> (Served, Client) {
    let served = Served::start_schema(OpenOptions::new(), SEARCHED);
    let mut client = served.client();
    put(
        &served,
        &mut client,
        vec![batch("notes", &documents(0, 25))],
    )
    .unwrap();
    served.commit(&mut client);
    put(
        &served,
        &mut client,
        vec![batch("notes", &documents(25, 31))],
    )
    .unwrap();
    (served, client)
}

/// ROADMAP 13.0.6's own [T]: a `Search` over the channel of a collection made by `CreateCollection`, its documents
/// put with `Put`. The response is the response JSON of SPEC §7.5.2 and carries the relaxation information of
/// §7.6: for a query that matches only relaxed, what was relaxed and each hit's level; for one that matches as
/// written, `exact` with nothing applied; and for a plain search, no level on the hits.
#[test]
#[allow(clippy::too_many_lines)] // one collection through a search of each kind, each with its response's fields
fn a_search_of_a_collection_made_over_the_channel_carries_the_relaxation() {
    let served = Served::start(OpenOptions::new());
    let mut client = served.client();
    let schema_json = concat!(
        r#"{"name": "shoes", "fields": {"title": {"type": "text", "stored": true}, "#,
        r#""price": {"type": "i64", "stored": true}}}"#
    )
    .to_owned();
    let request = proto::CreateCollectionRequest { schema_json };
    let created = served
        .runtime
        .block_on(client.create_collection(request))
        .unwrap()
        .into_inner();
    let messages = vec![batch(
        "shoes",
        &[
            r#"{"id": "a", "title": "red shoes", "price": 80}"#,
            r#"{"id": "b", "title": "blue shoes", "price": 60}"#,
            r#"{"id": "c", "title": "red hat", "price": 20}"#,
        ],
    )];
    // Put, not committed: on the writer a search finds a write that returned (SPEC §8.4), and the seq is the
    // create's.
    let seq = put(&served, &mut client, messages).unwrap();
    assert_eq!(seq, created.manifest_seq, "a Put asks for no commit");

    // A query that matches as written, searched as the collection's settings say (they relax).
    let request = format!(r#"{{"q": "red shoes", "relax": {RELAXED}}}"#);
    let found = search(&served, &mut client, "shoes", &request, 0).unwrap();
    assert_eq!(found.manifest_seq, seq, "read after the search");
    let response = parsed(&found.response_json);
    // The order is the text's: `serde_json` sorts the keys of the value it reads.
    assert_eq!(
        keys_as_written(&found.response_json, &response),
        ["hits", "facets", "relaxation", "query_truncated"],
        "the keys of SPEC §7.5.2, in its order"
    );
    assert_eq!(ids(&response), ["a"]);
    let relaxation = &response["relaxation"];
    assert_eq!(relaxation["level"].as_str().unwrap(), "exact");
    assert_eq!(relaxation["applied"], json!([]));
    assert_eq!(relaxation["original"].as_str().unwrap(), "red shoes");
    assert_eq!(relaxation["effective"].as_str().unwrap(), "red shoes");
    assert!(!relaxation["truncated"].as_bool().unwrap());
    assert!(!relaxation["filters_dropped"].as_bool().unwrap());
    let fallback = relaxation.as_object().unwrap().get("fallback");
    assert_eq!(fallback, None, "absent, never null");
    let hit = &response["hits"].as_array().unwrap()[0];
    assert_eq!(
        hit["document"],
        json!({"id": "a", "price": 80, "title": "red shoes"}),
        "the document as `get` writes it"
    );
    // And its keys in the order `get` writes them, read from the text: the first object after the response's
    // `"hits"` is the first hit, and the first after that hit's `"document"` is the document.
    let raw = found.response_json.as_str();
    let first_hit = raw.get(key_offset(raw, "hits")..).unwrap();
    let document = first_hit.get(key_offset(first_hit, "document")..).unwrap();
    assert_eq!(
        keys_as_written(document, &hit["document"]),
        ["id", "price", "title"],
        "the document as `get` writes it"
    );
    // A hit of a relaxed search states its level, also when the search stopped at L0.
    assert_eq!(hit["level"].as_str().unwrap(), "exact");
    assert_eq!(hit["step"].as_u64().unwrap(), 0);
    assert!(hit["rank_score"].as_f64().unwrap() > 0.0, "{hit:?}");
    assert!(!response["query_truncated"].as_bool().unwrap());

    // A query that matches only relaxed: no title holds "shoez". As written it finds nothing, which is not an
    // error, and a plain search's hits would have no level.
    let request = r#"{"q": "red shoez", "relax": false}"#;
    let found = search(&served, &mut client, "shoes", request, 0).unwrap();
    let response = parsed(&found.response_json);
    assert_eq!(ids(&response), Vec::<&str>::new());
    let relaxation = &response["relaxation"];
    assert_eq!(relaxation["level"].as_str().unwrap(), "exact");
    assert_eq!(relaxation["applied"], json!([]));

    let request = format!(r#"{{"q": "red shoez", "relax": {RELAXED}}}"#);
    let found = search(&served, &mut client, "shoes", &request, 0).unwrap();
    let response = parsed(&found.response_json);
    let relaxation = &response["relaxation"];
    assert_ne!(
        relaxation["level"].as_str().unwrap(),
        "exact",
        "{response:?}"
    );
    assert!(
        !relaxation["applied"].as_array().unwrap().is_empty(),
        "{response:?}"
    );
    assert_eq!(relaxation["original"].as_str().unwrap(), "red shoez");
    assert!(!relaxation["truncated"].as_bool().unwrap(), "{response:?}");
    let found_ids = ids(&response);
    assert_eq!(
        found_ids.first(),
        Some(&"a"),
        "the closest document first: {response:?}"
    );
    for hit in response["hits"].as_array().unwrap() {
        // What the relaxation did to find this hit: a level past L0, and the step that found it.
        assert_ne!(hit["level"].as_str().unwrap(), "exact", "{hit:?}");
        assert!(hit["step"].as_u64().unwrap() >= 1, "{hit:?}");
        assert!(
            hit.as_object().unwrap().get("rank_score").is_some(),
            "{hit:?}"
        );
    }

    // A plain search of a query that matches: `exact`, and its hits have no level, step or rank score.
    let request = r#"{"q": "red shoes", "relax": false}"#;
    let found = search(&served, &mut client, "shoes", request, 0).unwrap();
    let response = parsed(&found.response_json);
    assert_eq!(ids(&response), ["a"]);
    assert_eq!(response["relaxation"]["level"].as_str().unwrap(), "exact");
    // The order is the text's again: the first object after the response's `"hits"` is the first hit.
    let raw = found.response_json.as_str();
    let first_hit = raw.get(key_offset(raw, "hits")..).unwrap();
    assert_eq!(
        keys_as_written(first_hit, &response["hits"].as_array().unwrap()[0]),
        ["document", "score", "sort", "cursor"]
    );

    // Committed, the same search finds the same document, from the commit a reader of the file has.
    let committed = served.commit(&mut client);
    assert!(committed > seq, "{seq} -> {committed}");
    let found = search(&served, &mut client, "shoes", request, committed).unwrap();
    assert_eq!(found.manifest_seq, committed);
    assert_eq!(ids(&parsed(&found.response_json)), ["a"]);
    let reader = on_disk(&served.path);
    let read = reader.collection("shoes").unwrap();
    assert_eq!(read.search_json(request).unwrap().hits.len(), 1);

    drop(client);
    served.stop();
}

/// The differential test (ROADMAP 13.0.6): for each request, `response_json` is byte for byte the text the embedded
/// `search_json(...).to_json()` writes on the served database's own handle, with no write between the two.
#[test]
fn the_response_is_the_embedded_text_byte_for_byte() {
    let (served, mut client) = start_searched();
    let seq = served.stats(&mut client).manifest_seq;

    let top = r#"{"q": "red shoe", "relax": false, "limit": 4}"#;
    let second = format!(
        r#"{{"q": "red shoe", "relax": false, "limit": 4, "search_after": "{}"}}"#,
        last_cursor(&parsed(&embedded(&served, &served.notes, top)))
    );
    let relaxed = format!(r#"{{"q": "red shoe", "relax": {RELAXED}}}"#);
    let only_relaxed = format!(r#"{{"q": "red shoez", "relax": {RELAXED}, "limit": 5}}"#);
    let requests = [
        "{}",
        top,
        second.as_str(),
        relaxed.as_str(),
        only_relaxed.as_str(),
        r#"{"q": "nothing at all like it", "relax": false}"#,
        r#"{"q": "red", "relax": false, "filter": {"term": ["brand", "acme"]}, "limit": 50}"#,
        r#"{"q": "red", "relax": false, "soft_filter": {"range": ["rank", {"gte": 20}]}}"#,
        r#"{"q": "shoe", "relax": false, "sort": [{"field": "rank", "order": "desc"}], "limit": 3, "offset": 2}"#,
        r#"{"q": "shoe", "relax": false, "sort": ["score", {"field": "rank"}], "limit": 3}"#,
        r#"{"q": "red", "relax": false, "facets": ["brand", {"field": "brand", "size": 1}], "limit": 1}"#,
        r#"{"q": "red shoe", "relax": false, "explain": true, "limit": 2}"#,
        r#"{"q": "red shoe", "relax": false, "proximity": true, "limit": 2}"#,
        r#"{"q": "red", "fields": ["title^2"], "relax": false, "projection": ["rank"], "limit": 2}"#,
        r#"{"q": "red", "relax": false, "projection": "none", "limit": 2}"#,
        r#"{"q": "red", "relax": false, "limit": 0}"#,
        r#"{"q": "red", "relax": false, "limit": 3, "timeout_ms": 60000}"#,
    ];
    let (mut with_hits, mut relaxations) = (0, 0);
    for request in requests {
        let expected = embedded(&served, &served.notes, request);
        let found = search(&served, &mut client, "notes", request, seq).unwrap();
        assert_eq!(found.response_json, expected, "{request}");
        assert_eq!(found.manifest_seq, seq, "{request}");
        let response = parsed(&found.response_json);
        with_hits += usize::from(!response["hits"].as_array().unwrap().is_empty());
        relaxations += usize::from(response["relaxation"]["level"].as_str().unwrap() != "exact");
    }
    // The requests held what they were chosen for: pages with hits, a page with none, and a relaxed page.
    assert_eq!(
        with_hits,
        requests.len() - 2,
        "all but the page of no hit and `limit` 0"
    );
    assert_eq!(relaxations, 1, "one request matched only relaxed");
    // The second page is the one after the first: the cursor travelled through the server unchanged.
    let first = parsed(&embedded(&served, &served.notes, top));
    let after = search(&served, &mut client, "notes", &second, 0).unwrap();
    let after = parsed(&after.response_json);
    let whole = r#"{"q": "red shoe", "relax": false, "limit": 8}"#;
    let whole = parsed(&embedded(&served, &served.notes, whole));
    assert_eq!([ids(&first), ids(&after)].concat(), ids(&whole));

    drop(client);
    served.stop();
}

/// `min_seq` is checked first (SPEC §12.2): one above the newest commit is refused whatever else the request
/// holds, a collection that does not exist and a request that is not JSON included. It is a floor, not a snapshot:
/// the search runs on the newest state, and after a `Commit` the same `min_seq` is served.
#[test]
fn search_min_seq_is_checked_first_and_a_commit_serves_it() {
    let (served, mut client) = start_searched();
    let seq = served.stats(&mut client).manifest_seq;
    let request = r#"{"q": "red", "relax": false, "limit": 50}"#;

    // At the newest commit: served, and the controls for the order below answer by their own rules.
    let found = search(&served, &mut client, "notes", request, seq).unwrap();
    assert_eq!(found.manifest_seq, seq);
    assert_eq!(
        ids(&parsed(&found.response_json)).len(),
        31,
        "the 6 documents no call committed are found too"
    );
    let absent = search(&served, &mut client, "absent", request, seq).unwrap_err();
    assert_eq!(absent.code(), Code::NotFound, "{absent}");
    let bad = search(&served, &mut client, "notes", "not json", seq).unwrap_err();
    assert_eq!(bad.code(), Code::InvalidArgument, "{bad}");

    for min_seq in [seq + 1, u64::MAX] {
        for (collection, request_json) in [
            ("notes", request),
            ("absent", request),
            ("notes", "not json"),
            ("absent", "not json"),
            ("", ""),
        ] {
            let what = format!("min_seq {min_seq}, {collection:?}, {request_json:?}");
            let status =
                search(&served, &mut client, collection, request_json, min_seq).unwrap_err();
            assert_eq!(status.code(), Code::Aborted, "{what}: {status}");
            assert_eq!(
                text(status.metadata(), ERROR_CODE),
                Some("PERSIA_CONFLICT"),
                "{what}: {status:?}"
            );
            let id = request_id(status.metadata());
            assert_eq!(
                status.message(),
                format!(
                    "PERSIA_CONFLICT: min_seq {min_seq} is above the newest commit of this node, {seq} \
                     (request id {id})"
                ),
                "{what}"
            );
        }
    }

    // A commit serves the same `min_seq`, and the answer's seq is the commit's.
    let committed = served.commit(&mut client);
    assert_eq!(committed, seq + 1, "one commit");
    let found = search(&served, &mut client, "notes", request, committed).unwrap();
    assert_eq!(found.manifest_seq, committed);
    assert_eq!(ids(&parsed(&found.response_json)).len(), 31);
    assert_eq!(
        search(&served, &mut client, "notes", request, committed + 1)
            .unwrap_err()
            .code(),
        Code::Aborted
    );

    drop(client);
    served.stop();
}

/// The refusals of SPEC §12.2's table, one case for each row: the gRPC code, the embedded code's name under
/// `persia-error-code`, and the message the embedded API gives the same request on the served database's own
/// handle. The server adds no check of its own.
#[test]
#[allow(clippy::too_many_lines)] // one table of refusals, a block of cases for each row of SPEC §12.2
fn search_refusals_map_to_their_codes() {
    // Two collections of one schema, `notes` and `other`, with the same eight documents.
    let (served, other) = start_two_searched();
    let mut client = served.client();
    let rt = &served.runtime;
    let messages = vec![
        batch("notes", &documents(0, 8)),
        batch("other", &documents(0, 8)),
    ];
    put(&served, &mut client, messages).unwrap();
    let seq = served.stats(&mut client).manifest_seq;
    let good = r#"{"q": "red", "relax": false, "limit": 3}"#;

    // No collection of that name, whatever its form: the embedded lookup's answer, taken on a database of its own
    // (a lookup has no cursor in it). The request is not looked at: one that is not JSON is `NOT_FOUND` too.
    let dir = tempfile::tempdir().unwrap();
    let scratch = Db::open(dir.path().join("app.persia")).unwrap();
    for name in ["absent", "", "Not A Name/"] {
        let missing = scratch.collection(name).unwrap_err();
        assert_eq!(missing.code(), ErrorCode::NotFound, "{name:?}");
        for request_json in [good, "not json", ""] {
            let refused = search(&served, &mut client, name, request_json, 0).unwrap_err();
            let what = format!("Search of {name:?} with {request_json:?}");
            assert_refused(
                &refused,
                Code::NotFound,
                "PERSIA_NOT_FOUND",
                &missing,
                &what,
            );
        }
    }
    scratch.close().unwrap();

    // A request's JSON that is not valid (SPEC §7.1.4), and one over 1 MiB in a message far under the 17 MiB a
    // message may have: the fourth "too large" answer of SPEC §12.2 "Message sizes".
    let sized = |bytes: usize| {
        let filler = bytes - r#"{"q": "", "relax": false}"#.len();
        let words = "a ".repeat(filler / 2) + &"a".repeat(filler % 2);
        let request = format!(r#"{{"q": "{words}", "relax": false}}"#);
        assert_eq!(request.len(), bytes);
        request
    };
    let over = sized((1 << 20) + 1);
    let longest = sized(1 << 20);
    for (what, bad) in [
        ("an empty text", ""),
        ("text that is not JSON", "not json"),
        ("JSON that is not an object", "[]"),
        ("an unknown key", r#"{"query": "red"}"#),
        ("a repeated key", r#"{"q": "red", "q": "red"}"#),
        ("a value of another type", r#"{"q": 7}"#),
        ("a limit of another type", r#"{"q": "red", "limit": "3"}"#),
        ("null for a key", r#"{"q": null}"#),
        (
            "an unknown field in a filter",
            r#"{"q": "red", "filter": {"term": ["nope", 1]}}"#,
        ),
        (
            "proximity on a search that relaxes",
            r#"{"q": "red", "proximity": true}"#,
        ),
        ("a request of 1 MiB + 1", over.as_str()),
    ] {
        let same = embedded_refusal(&served, &served.notes, bad);
        assert_eq!(same.code(), ErrorCode::InvalidArgument, "{what}: {same}");
        let refused = search(&served, &mut client, "notes", bad, 0).unwrap_err();
        assert_refused(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &same,
            what,
        );
    }
    // The bound is the embedded API's, to the byte: a request of exactly 1 MiB is read and run. (Its answer is
    // not printed on a failure: it states the request's text.)
    let found = search(&served, &mut client, "notes", &longest, 0).unwrap();
    let same = found.response_json == embedded(&served, &served.notes, &longest);
    assert!(
        same,
        "a request of 1 MiB is answered as the embedded API answers it"
    );
    let response = parsed(&found.response_json);
    assert_eq!(ids(&response), [] as [&str; 0]);
    assert!(response["query_truncated"].as_bool().unwrap());

    // Cursors (SPEC §7.4). One of this collection and this request pages; a garbled one, another collection's and
    // another request's are refused.
    let first = parsed(&embedded(&served, &served.notes, good));
    let cursor = last_cursor(&first);
    let paged = |cursor: &str| {
        format!(r#"{{"q": "red", "relax": false, "limit": 3, "search_after": "{cursor}"}}"#)
    };
    let next = search(&served, &mut client, "notes", &paged(&cursor), 0).unwrap();
    assert_eq!(ids(&parsed(&next.response_json)).len(), 3);
    let mut flipped = cursor.clone().into_bytes();
    let last = flipped.last_mut().unwrap();
    *last = if *last == b'A' { b'B' } else { b'A' };
    let flipped = String::from_utf8(flipped).unwrap();
    let cut = cursor.get(..cursor.len() / 2).unwrap();
    let foreign = last_cursor(&parsed(&embedded(&served, &other, good)));
    assert_ne!(foreign, cursor);
    let another_request =
        format!(r#"{{"q": "shoe", "relax": false, "limit": 3, "search_after": "{cursor}"}}"#);
    let another_sort = format!(
        r#"{{"q": "red", "relax": false, "limit": 3, "sort": [{{"score": {{"order": "asc"}}}}], "search_after": "{cursor}"}}"#
    );
    for (what, bad) in [
        ("a cursor that is not a token", paged("not a token")),
        ("an empty cursor", paged("")),
        ("a cursor cut short", paged(cut)),
        ("a cursor with a character changed", paged(&flipped)),
        ("a cursor of another collection", paged(&foreign)),
        ("a cursor of another request", another_request),
        ("a cursor of another sort", another_sort),
    ] {
        let same = embedded_refusal(&served, &served.notes, &bad);
        assert_eq!(same.code(), ErrorCode::InvalidArgument, "{what}: {same}");
        let refused = search(&served, &mut client, "notes", &bad, 0).unwrap_err();
        assert_refused(
            &refused,
            Code::InvalidArgument,
            "PERSIA_INVALID_ARGUMENT",
            &same,
            what,
        );
    }

    // Past a limit: `offset + limit` over 10 000 (SPEC §7.4), more than 16 sort keys or facets, a facet's size
    // over 1000 (§7.5), a query limit of §7.1.3.
    let sort_keys = vec![r#""score""#; 17].join(", ");
    let many_sort_keys = format!(r#"{{"q": "red", "relax": false, "sort": [{sort_keys}]}}"#);
    let facets = vec![r#""brand""#; 17].join(", ");
    let many_facets = format!(r#"{{"q": "red", "relax": false, "facets": [{facets}]}}"#);
    // A filter nested deeper than `max_depth` (32). The text of `q` never fails, so no `q` reaches a limit.
    let deep = format!(
        r#"{{"q": "red", "relax": false, "filter": {}{{"exists": "title"}}{}}}"#,
        r#"{"not": "#.repeat(40),
        "}".repeat(40)
    );
    for (what, bad) in [
        (
            "a window over 10 000",
            r#"{"q": "red", "limit": 10000, "offset": 1}"#,
        ),
        ("a limit over 10 000", r#"{"q": "red", "limit": 10001}"#),
        ("17 sort keys", many_sort_keys.as_str()),
        ("17 facets", many_facets.as_str()),
        (
            "a facet of 1001 values",
            r#"{"q": "red", "relax": false, "facets": [{"field": "brand", "size": 1001}]}"#,
        ),
        ("a filter over the depth limit", deep.as_str()),
    ] {
        let same = embedded_refusal(&served, &served.notes, bad);
        assert_eq!(same.code(), ErrorCode::Limit, "{what}: {same}");
        let refused = search(&served, &mut client, "notes", bad, 0).unwrap_err();
        assert_refused(
            &refused,
            Code::ResourceExhausted,
            "PERSIA_LIMIT",
            &same,
            what,
        );
    }
    // The largest window is a page.
    let request = r#"{"q": "red", "relax": false, "limit": 10000}"#;
    let found = search(&served, &mut client, "notes", request, 0).unwrap();
    assert_eq!(ids(&parsed(&found.response_json)).len(), 8);

    // A timeout that has passed (SPEC §7.1.4): 0 has passed at the search's first read, on any clock, so the case
    // needs no wait. It is the search's own deadline, `DEADLINE_EXCEEDED`, not tonic's `CANCELLED`.
    for bad in [
        r#"{"q": "red", "relax": false, "timeout_ms": 0}"#,
        r#"{"q": "red", "timeout_ms": 0}"#,
    ] {
        let same = embedded_refusal(&served, &served.notes, bad);
        assert_eq!(same.code(), ErrorCode::Cancelled, "{bad}: {same}");
        let refused = search(&served, &mut client, "notes", bad, 0).unwrap_err();
        assert_refused(
            &refused,
            Code::DeadlineExceeded,
            "PERSIA_CANCELLED",
            &same,
            bad,
        );
    }

    // A stale cursor: a write between the pages, here another client's `Put` of one document. The cursor that
    // paged above is refused, with the code of a request that is not valid (ROADMAP 13.0.30).
    put(&served, &mut client, vec![batch("notes", &documents(8, 9))]).unwrap();
    let same = embedded_refusal(&served, &served.notes, &paged(&cursor));
    assert_eq!(same.code(), ErrorCode::InvalidArgument, "{same}");
    let refused = search(&served, &mut client, "notes", &paged(&cursor), 0).unwrap_err();
    assert_refused(
        &refused,
        Code::InvalidArgument,
        "PERSIA_INVALID_ARGUMENT",
        &same,
        "a stale cursor",
    );

    // No refused search wrote or committed anything, and the same connection still searches.
    assert_eq!(served.stats(&mut client).manifest_seq, seq);
    let found = search(&served, &mut client, "notes", good, seq).unwrap();
    assert_eq!(ids(&parsed(&found.response_json)).len(), 3);
    assert!(rt.block_on(other.get("d000")).unwrap().is_some());

    drop(client);
    served.stop();
}

/// A cursor's next page over the channel (SPEC §7.4, §12.2): the cursor of a page's last hit, sent back in
/// `search_after`, returns the hits that follow, page after page, each hit once; and once a write lands, by a
/// `Put` or by a `Commit` of what was put, the cursor of the page before is refused and a search from the top is
/// served. What makes a cursor stale is a write to its collection or a commit that publishes a snapshot (§8.4): a
/// `Commit` with nothing to flush publishes none and refuses no cursor, and a collection created beside the
/// cursor's own refuses it with no write to its collection.
#[test]
fn a_cursor_pages_through_the_hits_and_a_stale_one_is_refused() {
    let (served, mut client) = start_searched();
    let sorted = r#""q": "red shoe", "relax": false, "sort": [{"field": "rank"}], "limit": 7"#;
    let top = format!("{{{sorted}}}");

    let mut seen: Vec<String> = Vec::new();
    let mut request = top.clone();
    let mut cursors = Vec::new();
    for page in 0.. {
        assert!(page < 10, "the paging ends");
        let found = search(&served, &mut client, "notes", &request, 0).unwrap();
        let response = parsed(&found.response_json);
        let page_ids = ids(&response);
        if page_ids.is_empty() {
            break;
        }
        assert!(page_ids.len() <= 7);
        seen.extend(page_ids.iter().map(|id| (*id).to_owned()));
        let cursor = last_cursor(&response);
        request = format!(r#"{{{sorted}, "search_after": "{cursor}"}}"#);
        cursors.push(cursor);
    }
    // Every document once, in the sort's order, across the segment and the memtable.
    let expected: Vec<String> = (0..31).map(|n| format!("d{n:03}")).collect();
    assert_eq!(seen, expected);
    assert_eq!(cursors.len(), 5, "31 hits in pages of 7");

    // The second page again: served as long as nothing was written.
    let second = format!(r#"{{{sorted}, "search_after": "{}"}}"#, cursors[0]);
    let found = search(&served, &mut client, "notes", &second, 0).unwrap();
    assert_eq!(
        ids(&parsed(&found.response_json)),
        expected[7..14]
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
    );

    // A write: the cursor is stale.
    let stale = |served: &Served, client: &mut Client, request: &str, what: &str| {
        let refused = search(served, client, "notes", request, 0).unwrap_err();
        assert_eq!(refused.code(), Code::InvalidArgument, "{what}: {refused}");
        assert_eq!(
            text(refused.metadata(), ERROR_CODE),
            Some("PERSIA_INVALID_ARGUMENT"),
            "{what}: {refused:?}"
        );
        assert!(is_generated(&request_id(refused.metadata())), "{what}");
        let same = embedded_refusal(served, &served.notes, request);
        assert_eq!(refused.message(), same.message(), "{what}");
    };
    // A search from the top, and the request for the page after its last hit.
    let next_page = |served: &Served, client: &mut Client| {
        let found = search(served, client, "notes", &top, 0).unwrap();
        let response = parsed(&found.response_json);
        assert_eq!(ids(&response).len(), 7);
        format!(
            r#"{{{sorted}, "search_after": "{}"}}"#,
            last_cursor(&response)
        )
    };
    let late = r#"{"id": "d999", "title": "red shoe late", "brand": "acme", "rank": 999}"#;
    put(&served, &mut client, vec![batch("notes", &[late])]).unwrap();
    stale(&served, &mut client, &second, "after a Put");
    // A search from the top is served, finds the new document, and its cursor pages.
    let fresh = next_page(&served, &mut client);
    let found = search(&served, &mut client, "notes", &fresh, 0).unwrap();
    assert_eq!(ids(&parsed(&found.response_json)).len(), 7);
    // A commit that flushes moves the snapshot: the cursor from before it is stale too, with no write of a
    // document.
    let flushed = served.commit(&mut client);
    let refused = search(&served, &mut client, "notes", &fresh, 0).unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused}");
    stale(&served, &mut client, &fresh, "after a Commit that flushes");
    stale(&served, &mut client, &second, "an older cursor still");

    // A `Commit` with nothing to flush publishes no snapshot (SPEC §8.4): the seq stays, and a cursor from before
    // it still pages, to the same page.
    let kept = next_page(&served, &mut client);
    let before = search(&served, &mut client, "notes", &kept, 0).unwrap();
    assert_eq!(served.commit(&mut client), flushed, "nothing to flush");
    let after = search(&served, &mut client, "notes", &kept, 0).unwrap();
    assert_eq!(after.response_json, before.response_json);
    assert_eq!(ids(&parsed(&after.response_json)).len(), 7);

    // A commit that publishes a snapshot with no write to the cursor's collection, here a collection created
    // beside it (SPEC §8.4): the cursor records its snapshot's seq (§7.4), so it is stale.
    let created = proto::CreateCollectionRequest {
        schema_json: SEARCHED.replace("notes", "other"),
    };
    let created = served
        .runtime
        .block_on(client.create_collection(created))
        .unwrap()
        .into_inner();
    assert!(created.manifest_seq > flushed);
    stale(&served, &mut client, &kept, "after a CreateCollection");
    next_page(&served, &mut client);

    drop(client);
    served.stop();
}

/// A client that drops its `Search` call (SPEC §12.2): the server keeps serving, on the same connection and on a
/// new one. The call is in flight when it is dropped: one thread runs the database's jobs and a held job holds it,
/// so the search is queued behind it.
///
/// No counter is asserted here: a cancel has no acknowledgment to wait for, so the release of the held job could
/// win the race against the server's read of the reset. That a search dropped while it is queued never runs is the
/// unit test `a_search_dropped_before_its_job_starts_never_runs` of `src/service.rs`.
#[test]
fn a_client_that_drops_its_search_leaves_the_server_serving() {
    let served = Served::start_schema(OpenOptions::new().async_threads(1), TITLED);
    let rt = &served.runtime;
    let mut client = served.client();
    let documents = [r#"{"id": "a", "title": "red shoes"}"#];
    put(&served, &mut client, vec![batch("notes", &documents)]).unwrap();
    let seq = served.commit(&mut client);
    let request = r#"{"q": "red", "relax": false}"#;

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

    let mut searching = client.clone();
    let asked = proto::SearchRequest {
        collection: "notes".to_owned(),
        request_json: request.to_owned(),
        min_seq: 0,
    };
    let call = rt.spawn(async move { searching.search(asked).await });
    // `Stats` queues no job, so it is answered while the held job holds the database's one thread. Three answers
    // give the server time to read the `Search`, which was sent first; they do not show that its handler ran,
    // since the two calls are tasks of their own. What is shown is below: the search has no answer while the job
    // is held.
    for _ in 0..3 {
        assert_eq!(served.stats(&mut client).manifest_seq, seq);
    }
    assert!(!call.is_finished(), "the search waits for the held job");

    // The client cancels: its call is dropped, which resets the stream.
    call.abort();
    assert!(rt.within(LIMIT, call).unwrap_err().is_cancelled());
    release.send(()).unwrap();
    rt.within(LIMIT, held).unwrap();

    // The server serves a `Search` and a `Stats`, on the connection of the dropped call and on a new one.
    let mut fresh = served.client();
    for client in [&mut client, &mut fresh] {
        let found = search(&served, client, "notes", request, seq).unwrap();
        assert_eq!(ids(&parsed(&found.response_json)), ["a"]);
        assert_eq!(found.manifest_seq, seq);
        assert_eq!(served.stats(client).manifest_seq, seq);
    }

    drop((client, fresh));
    served.stop();
}

/// A response under the server's response limit is sent (SPEC §12.2 "Message sizes"), and the client's receive limit
/// decides what it reads. A page over tonic's default of 4 MiB fails in the client, with the client's own
/// `OUT_OF_RANGE` and none of the service's keys, and the same client reads it once `projection` narrows the page.
/// The server's own bound on a page is in `limits`.
#[test]
fn a_page_over_the_clients_receive_limit_fails_in_the_client() {
    let served = Served::start_schema(OpenOptions::new(), TITLED);
    let mut client = served.client();
    // Five documents of 1 MiB of title each: a page of them is over 4 MiB.
    let title = "red ".repeat(1 << 18);
    for n in 0..5 {
        let document = format!(r#"{{"id": "big{n}", "title": "{title}"}}"#);
        put(&served, &mut client, vec![batch("notes", &[document])]).unwrap();
    }
    let request = r#"{"q": "red", "relax": false, "limit": 5}"#;
    let whole = embedded(&served, &served.notes, request);
    assert!(whole.len() > 4 << 20, "{} bytes", whole.len());

    let status = search(&served, &mut client, "notes", request, 0).unwrap_err();
    assert_eq!(status.code(), Code::OutOfRange, "{status}");
    assert_eq!(text(status.metadata(), ERROR_CODE), None, "{status:?}");

    // The client's levers: `projection`, and `limit`.
    let narrowed = r#"{"q": "red", "relax": false, "limit": 5, "projection": "none"}"#;
    let found = search(&served, &mut client, "notes", narrowed, 0).unwrap();
    assert_eq!(
        found.response_json,
        embedded(&served, &served.notes, narrowed)
    );
    assert_eq!(ids(&parsed(&found.response_json)).len(), 5);
    let fewer = r#"{"q": "red", "relax": false, "limit": 3}"#;
    let found = search(&served, &mut client, "notes", fewer, 0).unwrap();
    assert_eq!(ids(&parsed(&found.response_json)).len(), 3);
    // And a client that raises its limit reads the whole page.
    let mut raised = served.client().max_decoding_message_size(8 << 20);
    let found = search(&served, &mut raised, "notes", request, 0).unwrap();
    assert_eq!(found.response_json, whole);

    drop((client, raised));
    served.stop();
}
