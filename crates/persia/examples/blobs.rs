//! Blobs (ROADMAP 10.3.2; SPEC §9.1, §9.6): store bytes with `Db::put_blob`, read them back whole and by range,
//! store a document with its blob in one call (`Collection::put_with_blob`), and see what a reference to a blob the
//! database does not hold does. Every round trip is checked byte for byte.
//!
//! ```sh
//! cargo run -p persia --example blobs
//! ```

use std::collections::BTreeMap;
use std::io::Read;

use persia::{Blob, BlobId, Db, Document, ErrorCode, PutBlobOptions};

fn main() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Db::open(dir.path().join("files.persia"))?;

    // Store bytes from any `Read`; the reference names the blob by the SHA-256 of its content (ADR-0002).
    let report = b"quarterly numbers: up 12%".to_vec();
    let options = PutBlobOptions::new()
        .mime("text/plain")
        .user_meta("filename", "q3.txt");
    let blob = db.put_blob(&report[..], &options)?;
    println!(
        "stored {} bytes of {} as {}",
        blob.size(),
        blob.mime(),
        blob.blob_id()
    );
    anyhow::ensure!(blob.size() == u64::try_from(report.len())?);
    anyhow::ensure!(blob.user_meta().get("filename").map(String::as_str) == Some("q3.txt"));

    // Read it back whole, as a `Read`, and by range.
    let mut whole = Vec::new();
    db.get_blob(&blob)?.read_to_end(&mut whole)?;
    anyhow::ensure!(whole == report, "the bytes read are the bytes stored");
    let range = db.get_blob_range(&blob, 10..17)?;
    println!("bytes 10..17: {:?}", String::from_utf8_lossy(&range));
    anyhow::ensure!(Some(range.as_slice()) == report.get(10..17));

    // The same bytes again are the same blob: content addressed, stored once.
    let again = db.put_blob(&report[..], &options)?;
    anyhow::ensure!(
        again == blob,
        "a second put of the same bytes is the same reference"
    );

    // A document and its blob in one call: the blob is durable before the document is logged (SPEC §9.6).
    let files =
        db.create_collection_json(r#"{"name": "files", "fields": {"title": {"type": "text"}}}"#)?;
    let title = files
        .schema()?
        .field("title")
        .ok_or_else(|| anyhow::anyhow!("no title field"))?
        .id();
    let photo = vec![0x89_u8, b'P', b'N', b'G', 0, 1, 2, 3];
    let doc = Document::new("photo-1").with(title, persia::Value::String("Cat".into()));
    let attached = files.put_with_blob(
        &doc,
        Blob::from_reader(&photo[..]).with_options(PutBlobOptions::new().mime("image/png")),
    )?;
    let stored = files
        .get("photo-1")?
        .ok_or_else(|| anyhow::anyhow!("photo-1 was put"))?;
    println!(
        "photo-1 references {} ({} bytes)",
        attached.blob_id(),
        attached.size()
    );
    anyhow::ensure!(
        stored.blob_ref() == Some(&attached),
        "the document carries its blob's reference"
    );
    anyhow::ensure!(db.get_blob_range(&attached, 0..8)? == photo);

    // A reference to a blob this database never stored is refused: nothing is logged.
    let dangling = persia::blob_ref(
        BlobId::from_bytes([9; 32]),
        3,
        "text/plain",
        64 << 10,
        BTreeMap::new(),
    )?;
    let mut doc = Document::new("ghost");
    doc.set_blob_ref(Some(dangling));
    let err = match files.put(&doc) {
        Ok(()) => anyhow::bail!("a dangling reference was accepted"),
        Err(err) => err,
    };
    println!("putting a document with a dangling blob reference: {err}");
    anyhow::ensure!(err.code() == ErrorCode::NotFound, "{err:?}");
    anyhow::ensure!(files.get("ghost")?.is_none(), "nothing was logged");

    db.close()?;
    Ok(())
}
