//! Collection handles (SPEC §6.2, §8.1; ROADMAP 10.1.2).

use std::fmt;
use std::sync::Arc;

use persia_engine::db::CollectionSnapshot;
use persia_engine::schema::{CollectionSchema, SchemaError};
use persia_engine::wal::Durability;

use crate::db::{Db, Inner};
use crate::{Error, ErrorCode, Result};

/// A handle on one collection of a database: what documents are put to, read from and searched in.
///
/// A `Collection` names its collection: it owns a share of the database (no lifetime, no lock), so it can move to
/// another thread and outlive the [`Db`] it came from. Every call reads the collection as the database has it at
/// that moment: after [`Db::drop_collection`] its calls fail with [`ErrorCode::NotFound`], and a collection created
/// again under the same name is the one they reach. After the database is closed (or dropped) they fail with
/// [`ErrorCode::Closed`]. Cloning a handle is cheap.
///
/// ```
/// use persia::{CollectionSchema, Db, ErrorCode};
///
/// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
/// # let dir = tempfile::tempdir()?;
/// let db = Db::open(dir.path().join("app.persia"))?;
/// let products = db.create_collection_json(r#"{"name": "products", "fields": {"title": {"type": "text"}}}"#)?;
/// assert_eq!(products.name(), "products");
/// assert!(products.schema()?.field("title").is_some());
///
/// let same = db.collection("products")?; // another handle on the same collection
/// db.close()?;
/// assert_eq!(same.schema().unwrap_err().code(), ErrorCode::Closed);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct Collection {
    pub(crate) db: Arc<Inner>,
    pub(crate) name: String,
    /// The durability of this handle's writes; the database's when `None`.
    pub(crate) durability: Option<Durability>,
}

impl fmt::Debug for Collection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Collection")
            .field("name", &self.name)
            .field("db", &self.db.path())
            .finish_non_exhaustive()
    }
}

impl Collection {
    /// The collection's name.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let notes = db.create_collection(persia::SchemaBuilder::new("notes").build()?)?;
    /// assert_eq!(notes.name(), "notes");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The collection's current schema (SPEC §6.2): its fields with their ids, ranking and relaxation settings.
    ///
    /// ```
    /// use persia::{FieldKind, SchemaBuilder, TextOptions};
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let schema = SchemaBuilder::new("notes").field("body", FieldKind::Text(TextOptions::default())).build()?;
    /// let notes = db.create_collection(schema.clone())?;
    /// assert_eq!(notes.schema()?, schema);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::NotFound`] if the collection was dropped; [`ErrorCode::Closed`] once the database is closed.
    pub fn schema(&self) -> Result<CollectionSchema> {
        self.read(|c| Ok(c.schema().clone()))
    }

    /// The collection's current schema as JSON text (SPEC §6.2): [`schema`](Self::schema) with every option written
    /// out, its field ids and analyzer versions included, on this crate's error type.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let notes = db.create_collection_json(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)?;
    /// let json = notes.schema_json()?;
    /// assert!(json.contains(r#""id":0"#)); // every option written out, the field ids included
    /// assert_eq!(json, notes.schema()?.to_json()?); // the same text, without the engine's error type
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`schema`](Self::schema). [`ErrorCode::Io`], the code of a broken invariant (ADR-0063 item 8), if the
    /// schema does not serialize.
    pub fn schema_json(&self) -> Result<String> {
        self.read(|c| schema_json(c.schema()))
    }

    /// Test hook: runs `f` while holding the database's writer mutex, as a long write would (ADR-0064 item 9); a
    /// panic in `f` poisons the writer as a write that panicked does.
    ///
    /// # Errors
    /// As a write: [`ErrorCode::ReadOnly`], [`ErrorCode::Closed`], [`ErrorCode::Poisoned`].
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn hold_writer_while<T>(&self, f: impl FnOnce() -> T) -> Result<T> {
        self.db.write("hold the writer", |_| Ok(f()))
    }

    /// Test hook (ROADMAP 15.2.9): `f` on the collection in the latest published snapshot, as every read of the
    /// facade takes it. The benches of `crates/persia/benches/search.rs` time the facade's stages against the
    /// engine's calls on the very snapshot a [`Collection::search`] would run on. Not an API: the engine's types.
    ///
    /// # Errors
    /// [`ErrorCode::Closed`], [`ErrorCode::NotFound`] if the collection was dropped.
    #[cfg(feature = "test-hooks")]
    #[doc(hidden)]
    pub fn with_snapshot<T>(&self, f: impl FnOnce(&CollectionSnapshot) -> T) -> Result<T> {
        self.read(|c| Ok(f(c)))
    }

    /// `f` on the collection in the latest published snapshot (SPEC §8.4): no lock held across it.
    pub(crate) fn read<T>(&self, f: impl FnOnce(&CollectionSnapshot) -> Result<T>) -> Result<T> {
        let snapshot = self.db.snapshot()?;
        let collection = snapshot
            .collection(&self.name)
            .ok_or_else(|| no_such_collection(&self.name))?;
        f(collection)
    }
}

/// The error of a call on a collection the database does not have.
pub(crate) fn no_such_collection(name: &str) -> Error {
    Error::new(ErrorCode::NotFound, format!("no collection named {name:?}"))
}

/// A stored schema as JSON text, on this crate's error type ([`Collection::schema_json`], ROADMAP 10.1.87;
/// [`Db::create_collection_json_stored`], ROADMAP 13.0.23).
fn schema_json(schema: &CollectionSchema) -> Result<String> {
    schema
        .to_json()
        .map_err(|err| unwritable_schema(schema.name(), err))
}

/// The failure to write a stored schema as JSON: `Io`, the code of an invariant that did not hold (ADR-0063 item 8,
/// amended). The schema is the database's, not the caller's text, so [`Error::wrap`] would mislead: it gives
/// `SchemaError::Json` the `InvalidArgument` of a schema text that does not parse.
fn unwritable_schema(collection: &str, err: SchemaError) -> Error {
    Error::with_source(
        ErrorCode::Io,
        format_args!("cannot write the schema of collection {collection:?} as JSON"),
        err,
    )
}

/// A create's commit published a snapshot without the collection it made: `Io`, the code of an invariant that did
/// not hold (ADR-0063 item 8). The collection is created all the same: the commit came first.
fn created_collection_unpublished(name: &str) -> Error {
    Error::new(
        ErrorCode::Io,
        format!("the collection {name:?} is not in the state its create published"),
    )
}

impl Db {
    /// Creates the collection `schema` describes (SPEC §6.2) and returns a handle on it. The creation is committed
    /// before this returns.
    ///
    /// ```
    /// use persia::{Db, ErrorCode, FieldKind, KeywordOptions, SchemaBuilder};
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = Db::open(dir.path().join("app.persia"))?;
    /// let schema = SchemaBuilder::new("users").field("email", FieldKind::Keyword(KeywordOptions::default())).build()?;
    /// let users = db.create_collection(schema.clone())?;
    /// assert_eq!(users.name(), "users");
    /// assert_eq!(db.create_collection(schema).unwrap_err().code(), ErrorCode::AlreadyExists);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::AlreadyExists`] if the database has a collection of that name; [`ErrorCode::Unsupported`] if the
    /// schema names an analyzer this open lacks; [`ErrorCode::ReadOnly`] on a read-only database;
    /// a commit that fails: [`ErrorCode::Io`], and [`ErrorCode::Poisoned`] for every later write;
    /// [`ErrorCode::Conflict`] or [`ErrorCode::Corrupt`], with nothing written, if the file was moved or cut from outside
    /// (SPEC §4.5.3).
    pub fn create_collection(&self, schema: CollectionSchema) -> Result<Collection> {
        self.inner.create_collection(schema)
    }

    /// [`Db::create_collection`] of the schema the JSON text `json` defines (SPEC §6.2).
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let err = db.create_collection_json(r#"{"name": "bad name!", "fields": {}}"#).unwrap_err();
    /// assert_eq!(err.code(), persia::ErrorCode::InvalidArgument);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::InvalidArgument`] for JSON that is not a valid schema ([`ErrorCode::Limit`] past a limit of SPEC
    /// §17); then as [`Db::create_collection`].
    pub fn create_collection_json(&self, json: &str) -> Result<Collection> {
        self.inner.create_collection_json(json)
    }

    /// [`Db::create_collection_json`] that also returns the JSON of the schema the call stored (SPEC §6.2): every
    /// option written out, its field ids and analyzer versions included, the text [`Collection::schema_json`] gives
    /// for the new collection. The text is this create's own: a drop of the collection, or another create of its
    /// name, that runs afterwards does not change it, where the handle reads the collection its name reaches at
    /// each call.
    ///
    /// ```
    /// use persia::{CollectionSchema, Db};
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// let db = Db::open(dir.path().join("app.persia"))?;
    /// let (notes, stored) =
    ///     db.create_collection_json_stored(r#"{"name": "notes", "fields": {"body": {"type": "text"}}}"#)?;
    /// assert!(stored.contains(r#""id":0"#)); // every option written out, the field ids included
    /// assert_eq!(stored, notes.schema_json()?);
    ///
    /// // The text is the create's own. The handle is a name: it follows a drop and another create.
    /// db.drop_collection("notes")?;
    /// db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?;
    /// assert_ne!(stored, notes.schema_json()?);
    /// assert!(CollectionSchema::from_json(&stored)?.field("body").is_some());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// As [`Db::create_collection_json`]. [`ErrorCode::Io`], the code of a broken invariant (ADR-0063 item 8), if
    /// the stored schema is not in the state the create published or does not serialize: the collection is created
    /// all the same.
    pub fn create_collection_json_stored(&self, json: &str) -> Result<(Collection, String)> {
        self.inner.create_collection_json_stored(json)
    }

    /// A handle on the collection named `name`.
    ///
    /// ```
    /// use persia::ErrorCode;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?;
    /// assert_eq!(db.collection("notes")?.name(), "notes");
    /// assert_eq!(db.collection("other").unwrap_err().code(), ErrorCode::NotFound);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::NotFound`] if the database has no such collection; [`ErrorCode::Closed`] once it is closed.
    pub fn collection(&self, name: &str) -> Result<Collection> {
        let snapshot = self.inner.snapshot()?;
        if snapshot.collection(name).is_none() {
            return Err(no_such_collection(name));
        }
        Ok(self.inner.handle(name.to_owned()))
    }

    /// The names of the database's collections, in ascending byte order.
    ///
    /// ```
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// db.create_collection_json(r#"{"name": "b", "fields": {}}"#)?;
    /// db.create_collection_json(r#"{"name": "a", "fields": {}}"#)?;
    /// assert_eq!(db.collection_names()?, ["a", "b"]);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::Closed`] once the database is closed.
    pub fn collection_names(&self) -> Result<Vec<String>> {
        let snapshot = self.inner.snapshot()?;
        Ok(snapshot
            .collections()
            .map(|(name, _)| name.to_owned())
            .collect())
    }

    /// Drops the collection named `name` and every document in it (SPEC §8.1), committing it before this returns.
    /// Handles on it fail with [`ErrorCode::NotFound`] from then on, until a collection of that name is created again.
    ///
    /// ```
    /// use persia::ErrorCode;
    ///
    /// # if cfg!(miri) { return Ok(()); } // real files: Miri's isolation has no filesystem
    /// # let dir = tempfile::tempdir()?;
    /// # let db = persia::Db::open(dir.path().join("app.persia"))?;
    /// let notes = db.create_collection_json(r#"{"name": "notes", "fields": {}}"#)?;
    /// db.drop_collection("notes")?;
    /// assert_eq!(notes.schema().unwrap_err().code(), ErrorCode::NotFound);
    /// assert_eq!(db.drop_collection("notes").unwrap_err().code(), ErrorCode::NotFound);
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    ///
    /// # Errors
    /// [`ErrorCode::NotFound`] if the database has no such collection; [`ErrorCode::ReadOnly`] on a read-only
    /// database; a commit that fails: [`ErrorCode::Io`], and [`ErrorCode::Poisoned`] for every later write;
    /// [`ErrorCode::Conflict`] or [`ErrorCode::Corrupt`], with nothing written, if the file was moved or cut from outside
    /// (SPEC §4.5.3).
    pub fn drop_collection(&self, name: &str) -> Result<()> {
        self.inner.drop_collection(name)
    }
}

// The bodies of the calls above, on the state every handle shares, so the async API (ADR-0064) runs them on its pool.
impl Inner {
    /// [`Db::create_collection`].
    pub(crate) fn create_collection(
        self: &Arc<Self>,
        schema: CollectionSchema,
    ) -> Result<Collection> {
        let name = schema.name().to_owned();
        self.write("create a collection", |db| {
            db.log_mut()
                .create_collection(schema)
                .map(drop)
                .map_err(Error::wrap)
        })?;
        Ok(self.handle(name))
    }

    /// [`Db::create_collection_json`].
    pub(crate) fn create_collection_json(self: &Arc<Self>, json: &str) -> Result<Collection> {
        self.check_writable("create a collection")?;
        let schema = CollectionSchema::from_json(json).map_err(Error::wrap)?;
        self.create_collection(schema)
    }

    /// [`Db::create_collection_json_stored`].
    pub(crate) fn create_collection_json_stored(
        self: &Arc<Self>,
        json: &str,
    ) -> Result<(Collection, String)> {
        self.check_writable("create a collection")?;
        let schema = CollectionSchema::from_json(json).map_err(Error::wrap)?;
        let name = schema.name().to_owned();
        let stored = self.write("create a collection", |db| {
            db.log_mut()
                .create_collection(schema)
                .map_err(Error::wrap)?;
            // Read here, inside the write: the writer mutex is still held, so the snapshot the create's commit just
            // published is the newest one and the collection of this name in it is the one this call made. Read
            // after `write` returned, a drop or another create of the name could have published in between, and
            // the text would be another collection's, or none (ROADMAP 13.0.23; ADR-0063, amended). No test fails
            // if this moves out of the closure: keep it here.
            let snapshot = db.log().snapshot();
            let created = snapshot
                .collection(&name)
                .ok_or_else(|| created_collection_unpublished(&name))?;
            schema_json(created.schema())
        })?;
        Ok((self.handle(name), stored))
    }

    /// [`Db::drop_collection`].
    pub(crate) fn drop_collection(&self, name: &str) -> Result<()> {
        self.write("drop a collection", |db| {
            db.log_mut()
                .drop_collection(name)
                .map(drop)
                .map_err(Error::wrap)
        })
    }

    /// A handle on the collection named `name`, at the database's durability.
    pub(crate) fn handle(self: &Arc<Self>, name: String) -> Collection {
        Collection {
            db: Arc::clone(self),
            name,
            durability: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::error::Error as _;

    use super::*;

    /// No schema value is known to fail the writer (it has no error that depends on a value), so the mapping
    /// `schema_json` uses is tested on the one error the writer can return.
    #[test]
    fn a_schema_that_does_not_serialize_is_io() {
        let failure = SchemaError::Json("key must be a string".to_owned());
        let text = failure.to_string();
        // The writer's error under its own mapping is the caller's code: what `schema_json` must not answer.
        assert_eq!(
            Error::wrap(failure.clone()).code(),
            ErrorCode::InvalidArgument
        );
        let err = unwritable_schema("notes", failure);
        assert_eq!(err.code(), ErrorCode::Io, "{err}");
        assert_eq!(
            err.message(),
            format!("cannot write the schema of collection \"notes\" as JSON: {text}")
        );
        assert_eq!(err.source().map(ToString::to_string), Some(text));
    }

    /// No call reaches the branch (a create's commit publishes the collection it made), so its error is tested as
    /// built. The code matters: this failure comes after the commit, and `NotFound`, the code of a name the
    /// snapshot lacks, would tell a caller, and a client of the server, that a committed create made nothing
    /// (ROADMAP 13.0.23).
    #[test]
    fn a_created_collection_missing_from_its_snapshot_is_io() {
        let err = created_collection_unpublished("notes");
        assert_eq!(err.code(), ErrorCode::Io, "{err}");
        assert_eq!(
            err.message(),
            "the collection \"notes\" is not in the state its create published"
        );
        // The name alone gives `NotFound` on a handle: the code this error must not have.
        assert_eq!(no_such_collection("notes").code(), ErrorCode::NotFound);
        assert!(err.source().is_none());
    }
}
