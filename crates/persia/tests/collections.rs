//! `Collection` handles: create, get, drop, schema inspection (ROADMAP 10.1.2; SPEC §6.2, §8.1).
#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)] // Tests: inputs are fixed.

use persia::{
    Collection, CollectionSchema, Db, ErrorCode, FieldKind, KeywordOptions, OpenOptions,
    SchemaBuilder, TextOptions,
};

fn products() -> CollectionSchema {
    SchemaBuilder::new("products")
        .field("title", FieldKind::Text(TextOptions::default()))
        .field("sku", FieldKind::Keyword(KeywordOptions::default()))
        .build()
        .unwrap()
}

#[test]
fn create_get_list_and_drop() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    assert_eq!(db.collection_names().unwrap(), Vec::<String>::new());

    let created = db.create_collection(products()).unwrap();
    assert_eq!(created.name(), "products");
    assert_eq!(created.schema().unwrap(), products());
    let err = db.create_collection(products()).unwrap_err();
    assert_eq!(err.code(), ErrorCode::AlreadyExists, "{err}");

    db.create_collection_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)
        .unwrap();
    assert_eq!(db.collection_names().unwrap(), ["notes", "products"]);
    let got = db.collection("products").unwrap();
    assert_eq!(got.schema().unwrap(), products());
    let missing = db.collection("nope").unwrap_err();
    assert_eq!(missing.code(), ErrorCode::NotFound);
    assert!(missing.message().contains("nope"), "{missing}");

    db.drop_collection("products").unwrap();
    assert_eq!(db.collection_names().unwrap(), ["notes"]);
    for handle in [&created, &got] {
        assert_eq!(handle.schema().unwrap_err().code(), ErrorCode::NotFound);
    }
    assert_eq!(
        db.drop_collection("products").unwrap_err().code(),
        ErrorCode::NotFound
    );
    assert_eq!(
        db.collection("products").unwrap_err().code(),
        ErrorCode::NotFound
    );

    // A collection created again under the name is the one the old handles reach.
    let again = SchemaBuilder::new("products").build().unwrap();
    db.create_collection(again.clone()).unwrap();
    assert_eq!(created.schema().unwrap(), again);
    db.close().unwrap();
}

#[test]
fn collections_and_schemas_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    db.create_collection(products()).unwrap();
    db.create_collection_json(r#"{"name": "dropped", "fields": {}}"#)
        .unwrap();
    db.drop_collection("dropped").unwrap();
    // Not even a close: the creation and the drop were committed when they returned.
    drop(db);
    let db = Db::open(&path).unwrap();
    assert_eq!(db.collection_names().unwrap(), ["products"]);
    assert_eq!(
        db.collection("products").unwrap().schema().unwrap(),
        products()
    );
}

#[test]
fn invalid_schema_json_is_an_invalid_argument() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    for bad in [
        "",
        "not json",
        r#"{"name": "x", "unknown": 1}"#,
        r#"{"name": "bad name", "fields": {}}"#,
        r#"{"name": "x", "fields": {"f": {"type": "nope"}}}"#,
    ] {
        let err = db.create_collection_json(bad).unwrap_err();
        assert_eq!(err.code(), ErrorCode::InvalidArgument, "{bad:?}: {err}");
    }
    assert_eq!(db.collection_names().unwrap(), Vec::<String>::new());
}

#[test]
fn a_read_only_database_shows_collections_and_creates_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let writer = Db::open(&path).unwrap();
    writer.create_collection(products()).unwrap();
    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    assert_eq!(reader.collection_names().unwrap(), ["products"]);
    assert_eq!(
        reader.collection("products").unwrap().schema().unwrap(),
        products()
    );
    let refused = reader
        .create_collection(SchemaBuilder::new("other").build().unwrap())
        .unwrap_err();
    assert_eq!(refused.code(), ErrorCode::ReadOnly, "{refused}");
    assert_eq!(
        reader.drop_collection("products").unwrap_err().code(),
        ErrorCode::ReadOnly
    );
    assert_eq!(
        reader
            .create_collection_json(r#"{"name": "other", "fields": {}}"#)
            .unwrap_err()
            .code(),
        ErrorCode::ReadOnly
    );
    // The reader keeps the state it opened: the writer's later collection is not in it.
    writer
        .create_collection_json(r#"{"name": "later", "fields": {}}"#)
        .unwrap();
    assert_eq!(reader.collection_names().unwrap(), ["products"]);
}

#[test]
fn handles_are_static_cross_threads_and_fail_closed_after_close() {
    fn assert_send_sync_static<T: Send + Sync + 'static>() {}
    assert_send_sync_static::<Collection>();
    assert_send_sync_static::<Db>();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let handle = db.create_collection(products()).unwrap();
    let copy = handle.clone();
    let from_thread = std::thread::spawn(move || copy.schema().map(|s| s.name().to_owned()))
        .join()
        .unwrap()
        .unwrap();
    assert_eq!(from_thread, "products");
    assert!(format!("{handle:?}").contains("products"));

    db.close().unwrap();
    assert_eq!(handle.schema().unwrap_err().code(), ErrorCode::Closed);
    // The file can be reopened while an old handle lives; the old handle stays closed.
    let reopened = Db::open(&path).unwrap();
    assert_eq!(handle.schema().unwrap_err().code(), ErrorCode::Closed);
    assert_eq!(reopened.collection("products").unwrap().name(), "products");

    let read_only = OpenOptions::new().read_only(true).open(&path).unwrap();
    let reader_handle = read_only.collection("products").unwrap();
    drop(read_only);
    assert_eq!(
        reader_handle.schema().unwrap_err().code(),
        ErrorCode::Closed
    );
    reopened.close().unwrap();
}

#[test]
fn calls_on_a_closed_database_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(dir.path().join("app.persia")).unwrap();
    let handle = db.create_collection(products()).unwrap();
    // Dropping is a close too.
    drop(db);
    assert_eq!(handle.schema().unwrap_err().code(), ErrorCode::Closed);
}

/// `schema_json` is `schema` as JSON (ROADMAP 10.1.87): it reads the collection the handle's name reaches at the
/// call, never a text kept from the create, and fails as `schema` fails.
#[test]
fn schema_json_follows_the_handles_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let handle = db.create_collection(products()).unwrap();
    let first = handle.schema_json().unwrap();
    assert_eq!(first, handle.schema().unwrap().to_json().unwrap());
    // The stored schema, every option written out: the field ids are in it.
    assert_eq!(CollectionSchema::from_json(&first).unwrap(), products());
    assert!(first.contains(r#""id":"#), "{first}");

    // A read-only open reads it too.
    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    assert_eq!(
        reader
            .collection("products")
            .unwrap()
            .schema_json()
            .unwrap(),
        first
    );
    drop(reader);

    db.drop_collection("products").unwrap();
    let dropped = handle.schema_json().unwrap_err();
    assert_eq!(dropped.code(), ErrorCode::NotFound, "{dropped}");
    assert!(dropped.message().contains("products"), "{dropped}");

    // A collection created again under the name is the one the old handle reads.
    let again = SchemaBuilder::new("products")
        .field("body", FieldKind::Text(TextOptions::default()))
        .build()
        .unwrap();
    db.create_collection(again.clone()).unwrap();
    let second = handle.schema_json().unwrap();
    assert_ne!(second, first);
    assert_eq!(second, again.to_json().unwrap());
    assert_eq!(second, handle.schema().unwrap().to_json().unwrap());

    db.close().unwrap();
    let closed = handle.schema_json().unwrap_err();
    assert_eq!(closed.code(), ErrorCode::Closed, "{closed}");
}

/// `create_collection_json_stored` returns, with the handle, the JSON of the schema the call stored (ROADMAP
/// 13.0.23): the text the new collection's handle reads, every option written out, not the caller's text.
#[test]
fn a_create_returns_the_json_of_the_schema_it_stored() {
    const TEXT: &str = r#"{"name": "products", "fields": {"title": {"type": "text"}, "sku": {"type": "keyword"}}}"#;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let (handle, stored) = db.create_collection_json_stored(TEXT).unwrap();
    assert_eq!(handle.name(), "products");
    assert_eq!(stored, handle.schema_json().unwrap());
    assert_eq!(stored, handle.schema().unwrap().to_json().unwrap());
    assert!(stored.contains(r#""id":0"#), "{stored}");
    assert_ne!(stored, TEXT);
    assert_eq!(
        CollectionSchema::from_json(&stored).unwrap(),
        handle.schema().unwrap()
    );

    // The create was committed with its schema: a reopen reads the same text.
    db.close().unwrap();
    let db = Db::open(&path).unwrap();
    let reopened = db.collection("products").unwrap();
    assert_eq!(reopened.schema_json().unwrap(), stored);

    // The text is the create's own, where a handle is a name: after a drop and a create of another schema under
    // the name, the second create returns its own text and the first handle reads the second collection.
    db.drop_collection("products").unwrap();
    let (again, other) = db
        .create_collection_json_stored(
            r#"{"name": "products", "fields": {"views": {"type": "i64"}}}"#,
        )
        .unwrap();
    assert_ne!(other, stored);
    assert!(
        other.contains("views") && !other.contains("title"),
        "{other}"
    );
    assert_eq!(again.schema_json().unwrap(), other);
    assert_eq!(reopened.schema_json().unwrap(), other);
    db.close().unwrap();
}

/// A create that is refused returns no text, with the code and the message `create_collection_json` gives the same
/// call, and changes nothing: no collection, no commit, the existing schema as it was.
#[test]
fn a_refused_create_returns_nothing_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app.persia");
    let db = Db::open(&path).unwrap();
    let handle = db.create_collection(products()).unwrap();
    let schema = handle.schema_json().unwrap();
    let seq = db.committed_seq().unwrap();

    for (text, code) in [
        (
            r#"{"name": "products", "fields": {}}"#,
            ErrorCode::AlreadyExists,
        ),
        ("", ErrorCode::InvalidArgument),
        ("not json", ErrorCode::InvalidArgument),
        (
            r#"{"name": "bad name", "fields": {}}"#,
            ErrorCode::InvalidArgument,
        ),
        (
            r#"{"name": "x", "fields": {"f": {"type": "nope"}}}"#,
            ErrorCode::InvalidArgument,
        ),
    ] {
        let plain = db.create_collection_json(text).unwrap_err();
        assert_eq!(plain.code(), code, "{text:?}: {plain}");
        let refused = db.create_collection_json_stored(text).unwrap_err();
        assert_eq!(refused.code(), code, "{text:?}: {refused}");
        assert_eq!(refused.message(), plain.message(), "{text:?}");
    }
    assert_eq!(db.collection_names().unwrap(), ["products"]);
    assert_eq!(handle.schema_json().unwrap(), schema);
    assert_eq!(
        db.committed_seq().unwrap(),
        seq,
        "a refused create commits nothing"
    );

    // A read-only database refuses it before it reads the text, as it refuses the plain create.
    let reader = OpenOptions::new().read_only(true).open(&path).unwrap();
    for text in [r#"{"name": "other", "fields": {}}"#, "not json"] {
        let plain = reader.create_collection_json(text).unwrap_err();
        assert_eq!(plain.code(), ErrorCode::ReadOnly, "{text:?}: {plain}");
        let refused = reader.create_collection_json_stored(text).unwrap_err();
        assert_eq!(refused.code(), ErrorCode::ReadOnly, "{text:?}: {refused}");
        assert_eq!(refused.message(), plain.message(), "{text:?}");
    }
    assert_eq!(reader.collection_names().unwrap(), ["products"]);
    drop(reader);
    db.close().unwrap();
}
