# ADR-0063: The public surface of the embedded API: facade types, a fixed re-export list, one opaque error with stable codes

- Status: proposed
- Date: 2026-11-23
- Related: SPEC §8.1, §9.6, §13, §14; ROADMAP 10.1.1–10.1.5, 10.1.9, 10.1.12, 10.5.1; ADR-0018, ADR-0051;
  `docs/sdk/c-abi.md`

## Context

`persia` was a stub over a hidden `internal` layer (ADR-0051). M10 makes it the crate users import, and the Go and
TypeScript bindings wrap exactly what it exposes (ADR-0018). The engine's types were written for the engine: a
`Database` whose writes take `&mut self`, options structs with public fields, twenty-odd error enums. Exposing them
would freeze the engine's shape. The owner decided the surface on 2026-11-23 (wave 7, decisions a and c).

## Decision

1. **Facade types for everything with behaviour.** Handles, options, requests, responses and errors are types of
   `persia`: `Db`, `OpenOptions`, `Collection`, `Blob`, `BlobReader`, `PutBlobOptions`, `BlockCacheStats`, `Error`,
   `ErrorCode`, and the request API (ROADMAP 10.1.3): `SearchRequest` (a builder, lowered to the engine's
   `QueryRequest`, ADR-0062), `SearchResponse`, `Hit` and `Relaxation`; a cursor crosses it as an opaque token
   (`String`). `Db`
   is `Send + Sync`, not `Clone`, with every method on `&self`. A `Collection` owns an `Arc` of the database (no
   lifetime), and its calls fail with `Closed` once the database is closed.
2. **A fixed allow-list of engine value types**, re-exported under `persia::` because they are plain values with no
   handle behind them: `Document`, `Value`, `CollectionSchema` and its field types (`SchemaBuilder`, `Field`,
   `FieldId`, `FieldKind`, `FieldType`, `TextOptions`, `KeywordOptions`, `AnalyzerRef`, `RankingConfig`,
   `RelaxationConfig` and the types those name), `Durability`, `BlobRef`, `BlobId`, and for search: `RelaxOptions`,
   `RelaxLevel`, `Filter` and `FilterValue`, `Sort` with `SortKey`, `Order` and `Missing`, `FacetRequest`,
   `FacetCounts` and `FacetValue`, `Explanation` and the explanation types its variants hold. Adding to the list is
   a decision recorded here.
3. **Never public:** `Database`, `DatabaseOptions`, `Snapshot`, `Segment`, `Container`, `Manifest`, `SearchPlan`,
   `Execution`, the query AST, and any error type of the engine, the blob store or the storage layer. No public
   signature of a facade type names one. The test hooks (`Db::maintain_now`, `committed_seq`, `is_mapped`,
   `OpenOptions::{clock, hold_maintenance, drop_wait, detached_into}`, `DetachedSlot`,
   `Collection::hold_writer_while`) exist only with the non-default `test-hooks` feature, which the crate's own tests
   turn on through a dev-dependency on itself; the hidden `persia::internal` layer (ADR-0051) is public only with the
   non-default `internal` feature, which `persia-cli` and the fuzz targets enable. The default build exposes neither,
   nor any engine handle or error type.
4. **The re-exported types keep their own methods**, which are part of the surface whether or not `persia`
   re-exports what they mention: `CollectionSchema::from_json` returns the engine's `SchemaError`, `Document::get`
   takes a `FieldId`. A caller can use such a value (`?` into `Box<dyn Error>`, print it) without naming its type.
   The facade offers a `persia::Result` path beside each one a caller needs (`Db::create_collection_json`,
   `Collection::put_json`, `Collection::get_json`), so a program can stay on one error type.
5. **`Document::set_blob_ref` is one of those methods.** SPEC §9.6 forbids a dangling reference, not the method:
   every `put` of a document that carries a reference pins the blob and checks that this database's store holds it
   before the document is logged, exactly as `put(doc, Blob::Stored(reference))` does, and fails with `NotFound`
   otherwise. A reference set by hand to a blob the database stored is the same as one `put_blob` returned.
6. **One opaque error.** `persia::Error` has `code() -> ErrorCode`, `message()` (also its `Display`), and the lower
   layer's error as `std::error::Error::source()`. It has no public constructor and no public variant. `Result<T>` is
   the alias.
7. **Stable codes.** `ErrorCode` is a `#[non_exhaustive]` enum whose `number()` and `as_str()` are the numbers and
   names of the C ABI's table (`docs/sdk/c-abi.md`): 1 to 12 as designed there, 6 widened to a URL scheme this build
   has no backend for (every scheme but `file://`, owner decision b: an unknown scheme is not
   malformed input), and three appended: 13 `PERSIA_READ_ONLY`, 14 `PERSIA_POISONED` (a failed write stopped the
   writer; reopen), 15 `PERSIA_CANCELLED` (deadline or cancel). 9 `BUSY` and 10 `PANIC` are reserved for the ABI and
   never returned from Rust. The list is append-only. (Appended 2026-12-29 by ADR-0080: 16
   `PERSIA_UNAUTHENTICATED`, reserved for the server and never returned from Rust.)
8. **The mapping is one module**, `crates/persia/src/error/classify.rs`: one exhaustive `match` per engine error enum,
   so a new variant does not compile until it has a code. Choices that are not obvious:
   - A missing document is `Ok(None)` from `get` in Rust; the ABI turns it into `NOT_FOUND`.
   - Limits of SPEC §17 are `LIMIT` (a document, id, keyword or term too long, too many fields, values, terms,
     clauses, expansions, sort keys or facets, the result window); an empty id is `INVALID_ARGUMENT`.
   - An analyzer the open lacks (`UnregisteredAnalyzer`) is `UNSUPPORTED`: SPEC §6.2.2 cannot tell a newer build's
     built-in from one the caller did not register.
   - A refused refresh of a read-only handle (another database or an older state at the path) is `CONFLICT`.
   - A bind whose outcome is unknown is `TRANSIENT` (binding again is safe: blobs are content-addressed), or
     `POISONED` when the pack stopped writing. A contended reader lease is `TRANSIENT` (open again).
   - **Fallbacks.** A failure that fits no code, an allocation that failed or an internal invariant that did not
     hold (`DatabaseError::Internal`, `ApplyError`), is `IO`. The engine's `#[non_exhaustive]` enums are all errors of
     a search request: a variant this build does not know is `INVALID_ARGUMENT`.
9. **Storage and format errors are classified by kind.** `persia` may not depend on `persia-storage` or
   `persia-format` (`cargo xtask check-deps`). Each of their errors has a `kind()`: `persia_format::ErrorKind`,
   `persia_storage::container::ErrorKind` and `persia_storage::ErrorKind`, plain enums (not `#[non_exhaustive]`) that
   the engine re-exports as `persia_engine::error_kinds`. `classify.rs` maps them with exhaustive matches, so a class
   added or renamed below fails to compile there, and a table test lists every class with its code. Nothing is read
   from an error's `Debug` or `Display` text. (Until 2026-11-24 the variant's `Debug` name was read; replaced in
   review.)
10. **The surface is guarded by a committed snapshot** (ROADMAP 10.1.12), recorded with that leaf. `cargo semver-checks`
    waits for the first publish (ROADMAP 10.5.1). (Since ROADMAP 10.5.12 CI's `semver` job runs it against the release
    on crates.io; it does not follow the re-exports of item 4, so since ROADMAP 10.5.29 the same job also compares,
    while the workspace's version is a release there, this snapshot with the one in the release's package and fails a line of the release that is gone or changed, and a
    variant added where the release shows no `#[non_exhaustive]`, unless `[Unreleased]` declares a break of `persia`.
    Since ROADMAP 10.5.32 a changed line that breaks no caller, such as a renamed parameter, passes without that
    declaration when `scripts/semver-accepted.txt` pairs it with the line that replaces it; an entry the change does
    not need fails, and the release PR empties the list. Since ROADMAP 10.5.33 the snapshot marks a plain struct
    with a private field `{ /* private fields */ }`, and the job also fails a field added to a struct the release
    shows as buildable, neither marked nor `#[non_exhaustive]`.)

## Consequences

- The engine can change `Database`, its options and its errors without a breaking change of `persia`. It cannot
  change the re-exported value types without one: the allow-list is where the engine's shape is frozen.
- A caller branches on fifteen codes, never on an engine error. Detail the codes lose (which document of a batch
  was rejected, the resume token of an interrupted upload) is in the message and behind `source()` only.
- Item 9 adds a small, stable classification API to `persia-format` and `persia-storage` (one `kind()` each), and
  one re-export module to the engine, instead of re-exporting their whole error types.
- `IO` covers "none of the above". A caller cannot tell a bug from a failed disk by the code; a dedicated code
  (`16 PERSIA_INTERNAL`) can be appended if that matters.
- **What the re-exports freeze.** Item 4 makes every public method and field of the re-exported types part of
  `persia`'s surface, including some that are engine detail: `CollectionSchema::hash`, `hash_at` and
  `canonical_index_definition`; `CollectionSchema::from_json_in` and `AnalyzerRef::parse_in`, which name
  `persia_analysis::AnalyzerRegistry`; `Document::encode`, `decode` and `encoded_id` (the binary encoding of SPEC
  §6.4.2); `Document::extra` and `insert_extra`, which expose `serde_json::Value`; and the schema types that are not
  `#[non_exhaustive]` (`TextOptions`, `KeywordOptions`, `RankingConfig`, `RelaxationConfig`, `FieldKind`, `FieldType`,
  `Level`, `Fallback`, `FilterRelaxation`, `RankFn`, `StaticRank`), whose public fields and variants cannot grow
  without a breaking change. Marking them `#[non_exhaustive]` and trimming that surface is ROADMAP 10.1.16, due
  before the first publish (10.5.1).
- **A classification rule beyond the tables:** corruption wins. An engine or documents error that reports
  corruption anywhere (`is_corruption()`, also in the later step of a `ThenFailed`) is `CORRUPT`, whatever came
  first: a damaged file is never reported as the lesser failure in front of it.

## Alternatives considered

- **Re-export the engine's `Database` behind a thin wrapper.** Less code, and every engine refactor becomes a
  breaking change of the product's API.
- **A public error enum with data** (`Error::NotFound { collection }`). Each variant's fields become API, and the
  bindings can carry only a code and a message anyway.
- **`From<DatabaseError> for persia::Error` as public impls.** They would put the engine's error types in the
  public surface; the conversions are crate-private functions instead.
- **Wrapper types for `Document` and `CollectionSchema`.** A parallel value model to keep in step with the engine's,
  for types that are already plain data with a documented JSON form (SPEC §6.2, §6.4.1).

## Amendment (2026-11-26): the facade's own blob options (ROADMAP 10.1.15)

`PutBlobOptions` was the `internal` layer's struct, re-exported, whose public fields named two `persia-blob` types
that are on no list here (`ChunkSize`, `ResumeToken`): a caller could not set `chunk_size` or `resume` without
depending on `persia-blob`. The owner chose a facade type over adding the two to item 2:

- `persia::PutBlobOptions` is the facade's own `#[non_exhaustive]` struct with private fields: `new()` (also
  `Default`) and one consuming setter per option, `mime`, `user_meta(key, value)` (adds one entry), `expected_id`,
  `expected_size`, `chunk_size(u32)` (bytes), `bind_budget(Duration)` and `resume(ResumeToken)`. It converts to the
  blob layer's options inside the facade, when the blob is stored; a chunk size outside 64 KiB..=64 MiB is then
  `INVALID_ARGUMENT`, and the blob layer checks the rest as before.
- `persia::ResumeToken` is the facade's value of SPEC §9.4's token, the upload id (`u128`) and the chunk size
  (`u32`): `new(upload_id, chunk_size)`, `upload_id()`, `chunk_size()`, so a caller can keep it across a restart.
  `Error::resume_token()` finds it behind an interrupted upload's error (a downcast of the source chain, never its
  text). This narrows the first Consequence above: the resume token is no longer reachable only through `source()`.
- `persia::Blob` is the facade's own enum too (the same variants, `Reader`, `Path` and `Stored`, holding the facade's
  options), since its `with_options` takes them; it converts to the `internal` layer's `Blob` the same way.

No public signature of `persia` names a `persia-blob` type now other than `BlobRef` and `BlobId` (item 2).

## Amendment (2026-11-26): `#[non_exhaustive]` and the trim of the re-exported engine types (ROADMAP 10.1.16)

The Consequence "What the re-exports freeze" listed what item 4 made part of `persia`'s surface. Each item is now
hidden, wrapped or kept, before the first publish (ROADMAP 10.5.1):

| Item | Decision |
|---|---|
| `TextOptions`, `KeywordOptions`, `RankingConfig`, `RelaxationConfig`, `StaticRank` | **`#[non_exhaustive]`.** The public fields stay (read them, or set them on a value you have), so a field can be added; another crate cannot write a struct literal, so each gets one consuming setter per field (`TextOptions::default().boost(3.0).positions(true)`, `StaticRank::new("sales").weight(0.5)`, `RelaxationConfig::default().min_results(5)`, ...). |
| `FieldKind`, `FieldType`, `Level`, `Fallback`, `FilterRelaxation`, `RankFn` | **`#[non_exhaustive]`**: a variant can be added; a match outside the engine needs a wildcard arm. The fields of `FieldKind`'s struct variants (`I64 { stored }`, ...) are **kept** exhaustive on purpose: they are the field's options, and a new option of those types would be a new variant holding an options struct, as `Text` and `Keyword` do. |
| `CollectionSchema::hash`, `hash_at`, `canonical_index_definition` | **Hidden** (`#[doc(hidden)]` on the engine's methods): the schema hash segments record (SPEC §6.2.5) is format detail, and `hash` named `SchemaHash`, on no list here. The engine, its tests and the CLI still call them. |
| `CollectionSchema::from_json_in`, `AnalyzerRef::parse_in` | **Hidden**: they take `persia_analysis::AnalyzerRegistry`, which `persia` does not export, and the facade has no way to register an analyzer yet. A registry option of `OpenOptions` would bring a facade path back. |
| `Document::encode`, `decode`, `encoded_id` | **Hidden**: the binary encoding of SPEC §6.4.2 is the engine's; a caller has the JSON form (`Collection::get_json`, `Document::to_json`) and the typed values. |
| `Document::extra`, `insert_extra` | **Kept**: the extra fields of a collection that is not `strict` (SPEC §6.4.1) are a user feature, and `serde_json::Value` is how they are typed. `serde_json` 1.x becomes a public dependency of `persia` (as `serde` is through `Collection::put_struct`), so a major version of `serde_json` would be a breaking change of `persia`. |

"Hidden" is `#[doc(hidden)]`, as for `persia::internal` (ADR-0051): the methods stay callable, outside the documented
surface and the public-API snapshot (ROADMAP 10.1.12), and carry no stability promise. In-repo users that need one
keep calling it through the engine, or through `persia::internal`; none moved to a new public item.

## Amendment (2026-11-26): the public-API snapshot is `cargo xtask public-api` (ROADMAP 10.1.12)

Item 10 left the snapshot to ROADMAP 10.1.12, and Step 0 decision (a) of wave 7 had named a `cargo public-api`
snapshot. The owner replaced it (2026-11-25): the repository's own `cargo xtask public-api`, with no `cargo-public-api`
to install, in the repo tooling that already reads JSON (`serde_json`, allowed in `xtask`).

1. **What it reads.** rustdoc's JSON (an unstable output, built with the dated nightly of `.github/nightly-toolchain`,
   as Miri and the fuzz targets are) for `persia` and for the workspace crates it re-exports from (`persia-engine`,
   `persia-blob`, `persia-format`, `persia-analysis`), into `target/public-api`. The renderer reads one format version
   (61, the pinned nightly's) and refuses another, so bumping the nightly is where it is updated.
2. **Re-exports expanded.** rustdoc's JSON keeps a re-export of another crate's item as a `use`, even with
   `#[doc(inline)]` (which `persia`'s re-exports now carry, for its HTML docs). The renderer follows each one into the
   defining crate's JSON and lists the item's fields, variants, methods and trait impls under the path a user writes
   (`persia::TextOptions::boost`); signatures name a type by that path when the surface reaches it, else by its
   canonical path (`persia_engine::schema::SchemaError`, `core::option::Option`).
3. **What it lists.** One sorted line per public item, field, variant, method, associated item and trait impl, with
   `#[non_exhaustive]`; auto-trait impls only for `Send`, `Sync`, `Unpin`, `UnwindSafe` and `RefUnwindSafe`; no
   blanket impls, no `StructuralPartialEq`, no docs. `#[doc(hidden)]` items are not in the JSON, so the hidden engine
   detail of the 10.1.16 amendment is not listed.
4. **Which features.** The ones a user can enable and rely on: the default and `async`. Not `internal` (the hidden
   layer, ADR-0051) or `test-hooks`, which are not stable.
5. **The gate.** The listing is committed as `crates/persia/public-api.txt`; `just public-api` regenerates it, and
   `cargo xtask public-api --check` (CI's `repo-checks` job, and `just repo-checks`) fails with the lines added and
   removed when the surface moved without the file.
6. **Generated on Linux.** rustdoc renders the target it runs on, so the committed file is the surface on Linux
   (x86_64): CI's `repo-checks` job runs on `ubuntu-latest`. Items behind `cfg(windows)` or another target are not in
   it; none of `persia`'s public items is target-specific today.
7. **No rustdoc warning** (ROADMAP 10.1.49). The build of item 1 runs rustdoc with `-D warnings`, so a rustdoc
   warning in `persia` or a crate it re-exports from (`persia-engine`, `persia-blob`, `persia-format`,
   `persia-analysis`), such as a broken or private intra-doc link, fails `cargo xtask public-api` and its `--check`
   in CI. Here rather than a `cargo doc` line in the lint job: it is the one CI step that already runs rustdoc on
   those crates, so the gate costs no second documentation build, and these are the crates whose docs a `persia`
   user reads (re-exported items carry their defining crate's docs). The crates `persia` does not re-export from
   (`persia-storage`, `persia-cli`, `persia-server`, `persia-proto`, `persia-docs`, `persia-testutil`, `xtask`: every
   crate other than `persia` and the four above) are not gated.

## Amendment (2026-11-26): `Correction` and `FallbackOrder` join item 2 (ROADMAP 10.1.25, review)

`persia::Relaxation` has typed getters for what the response JSON states beside its public fields: `corrected()`
(`&[Correction]`), `fallback()` (`Option<FallbackOrder>`) and `filters_dropped()`. The two engine types they name are
plain values of the relaxation cascade, re-exported under `persia::` beside `RelaxLevel`; `Correction` is now
`#[non_exhaustive]`, so its fields can grow. `persia::Blob` is `#[non_exhaustive]` too.

## Amendment (2026-11-27): the rest of the engine and format detail on the re-exported types (ROADMAP 10.1.29)

The public-API snapshot (`crates/persia/public-api.txt`) showed engine and format detail beyond the 10.1.16 list. Each
item is now hidden, wrapped or kept; "hidden" is `#[doc(hidden)]` as in the 10.1.16 amendment (callable, outside the
documented surface and the snapshot, no stability promise):

| Item | Decision |
|---|---|
| `BlobRef::new`, which returns `persia_format::error::EncodeError` | **Hidden and wrapped.** Callers do build references by hand (a reference kept outside the database, item 5; the mismatched references of ROADMAP 10.1.33), so hiding it alone would leave no typed way to build one. The facade's wrap is the free function `persia::blob_ref(blob_id, size, mime, chunk_size, user_meta) -> persia::Result<BlobRef>`, with the same value rules (SPEC §9.1) and `INVALID_ARGUMENT` when one does not hold (the format layer's error is its `source()`). A free function, not a method: `BlobRef` is another crate's type, so `persia` cannot add an inherent constructor, and a facade wrapper type of `BlobRef` would be the parallel value model this ADR's alternatives turned down. Keeping `new` would have left a format-layer error type in a public signature, which item 3 rules out for every type but the re-exported values' own methods of item 4. |
| `BlobRef::encode`, `decode`, `encoded_len` (naming `persia_format::writer::Writer`, `reader::Reader` and `error::Result`) | **Hidden**: the binary encoding of SPEC §9.1 is the format layer's, as `Document::encode` is the engine's (10.1.16). A caller has the getters and the reference's JSON form in a document (`blob`, SPEC §6.4.1). |
| `BlobRef::VERSION`, `MAX_ENCODED_LEN` | **Hidden** with the encoding they describe. The value-rule constants `MAX_CHUNK_SIZE`, `MAX_MIME_LEN`, `MAX_META_ENTRIES`, `MAX_META_KEY_LEN` and `MAX_META_VALUE_LEN` are **kept**: they are the limits `persia::blob_ref` checks. |
| `Filter::from_json`, `Filter::validate`, which take `persia_engine::query::limits::QueryLimits` (and return `QueryError`) | **Hidden**: `persia` does not export `QueryLimits`, so a program that depends on `persia` alone could not call them. A search checks its request's filters (`Collection::search`), and `Collection::search_json` reads them from a request's JSON. If a caller needs a filter parsed from JSON on its own, a facade method that applies the default limits can be added. |
| The engine error types the re-exported values' methods return: `SchemaError` (`CollectionSchema::from_json`, `to_json`, `SchemaBuilder::build`), `EvolutionError` (`CollectionSchema::evolve`), `DocumentError` (`Document::from_json`, `to_json`, `validate`), `RequestError` (`FacetRequest::new`, `Sort::new`), `RelaxError` (`RelaxOptions::from_json`, `validate`) | **Kept**, as item 4 decided: they are the values' own methods, named by their canonical path and not re-exported; a caller uses them through `?` into `Box<dyn Error>` and prints them, and the facade offers a `persia::Result` path beside each one a caller needs (`Db::create_collection_json`, `Collection::put_json`, `get_json`, `search_json`). |
| `persia_format::blob::ParseBlobIdError`, the `Err` of `BlobId`'s `FromStr` | **Kept**, as item 4's errors are. The snapshot does not show it: the renderer lists a trait impl, not its associated types. |

No public signature in the snapshot names a `persia_format` type now; the engine types it names are the errors of
the last two rows. The snapshot test (`the_committed_snapshot_lists_only_what_is_kept_on_purpose` in
`xtask/src/public_api/tests.rs`) checks that none of the hidden items, `persia_format::` or `QueryLimits` is listed,
and that `persia::blob_ref` is.

## Amendment (2026-11-27): a filter in its JSON form on `SearchRequest` (ROADMAP 10.1.35)

With `Filter::from_json` hidden (10.1.29: it takes the engine's `QueryLimits`), a caller could send a filter's JSON
only inside a whole request JSON (`Collection::search_json`). The facade now takes it on the request builder:
`SearchRequest::filter_json(impl Into<String>)` and `soft_filter_json(impl Into<String>)` hold the text of one SPEC
§7.1.2 object, and the search parses it when it runs (SPEC §7.1.4), with the parser `search_json` reads `filter` and
`soft_filter` with (`Filter::from_json`, which the `filter_json` fuzz target covers), against the schema of the
snapshot the search runs on and under the database's query limits. Those are SPEC §7.1.3's defaults, which the facade
applies itself, in one place (`query_limits` in `crates/persia/src/search.rs`) that the request-JSON path, the filter
JSON and the run all take; `QueryLimits` stays unexported. Each setter takes its request's one hard or soft filter, as
`filter` and `soft_filter` do: the later call is the one kept.

**Why a setter, and not a facade parser that returns a `Filter`** (the other form 10.1.29 named): the request builder
is the facade's one way to state a search, it holds no schema, and what it takes by name is resolved when it runs
(`fields`), so a filter by name fits there and nowhere new is needed: no method on `Collection` or `AsyncCollection`,
no async form, no schema to pass. It parses the text where `search_json` does, on the same snapshot, so the two forms
cannot drift apart: the same filter selects the same documents, ranks them alike and pages with the same cursors
(the cursor's request fingerprint, ROADMAP 10.1.24, hashes the parsed filter). A parser on `Collection` would check a
filter against the schema of the moment it is called, which the search checks again on its own snapshot, and would
need an async twin. What the setter does not give is a typed `Filter` to combine with one built in code (an `and` of
the two); a caller writes the whole filter in one of the two forms. If that need appears, a parser can be added beside
the setter without changing it.

**Errors** are the search's, by `ErrorCode` (item 8): text that is not a filter (malformed, a repeated key, an unknown
operator or field, a value of another type, longer than 1 MiB) is `INVALID_ARGUMENT`; a filter past `max_terms`,
`max_clauses` or `max_depth` is `LIMIT`, as it is inside a request JSON and as every query past a SPEC §7.1.3 limit
is. (ROADMAP 10.1.35's text says `INVALID_ARGUMENT` for a filter past the limits; that would make the two forms of
one filter fail with two codes and contradict item 8, so it is `LIMIT`.) The message names the setter
(`filter_json: ...`). Tests: `crates/persia/tests/filter_json.rs` (seeded cases: the response JSON of a filter given
to the setter equals the one of the same filter inside a request JSON, or both fail with one code; one test per
limit; refused text; the later setter kept; a cursor of one form pages the other).

## Amendment (2026-11-27): the website guides are checked against the public surface, outside `persia` (ROADMAP 10.1.34, 10.1.41, 10.1.42, 10.1.43, 10.1.53)

ROADMAP 10.1.34 made the Rust samples of two website guides doctests of `persia` (`crates/persia/src/guides.rs`,
`#[doc = include_str!("../../../website/...")]`). A crate's directory is all `cargo package` ships, so those paths
would have failed the first publish of `persia`; its unit test of the C ABI table (`docs/sdk/c-abi.md`) read outside
the crate too.

1. **A crate that is never published holds the checks: `crates/persia-docs`** (`publish = false` written in its
   manifest, not inherited, so it stays when `persia`'s is flipped). Its library is empty but for a
   `#[cfg(doctest)] mod guides;`, one item per page whose doc is the page; its `tests/c_abi_codes.rs` checks the C ABI
   table against `ErrorCode::ALL` (`persia`'s own unit test still pins `ALL` to the append-only snapshot). It has
   `persia` as its one internal dependency, a dev-dependency, with the features a user relies on (the default and
   `async`, item 4 of the snapshot amendment), and `tempfile` for the pages' temporary directories. `ALLOWED` in
   `xtask/src/check_deps.rs` lists it with `persia`; the no-async walk (`EMBEDDED` in
   `xtask/src/check_deps/no_async.rs`) includes it, since a runtime among its dev-dependencies would be one a sample
   could use. Not an xtask step: xtask may depend only on `persia-format`, and rustdoc compiling the samples against
   the real crate is the check.
2. **Which `persia` the samples see.** A doctest gets an `--extern` for each dependency of the crate under test:
   here its dev-dependencies `persia` and `tempfile` (the pages' temporary directories), so `persia_engine::...`
   does not resolve. Built alone (`cargo test -p persia-docs`),
   `persia` has the default and `async` features, and `persia::internal` (private without `internal`) does not
   compile. Inside `cargo test --workspace` cargo's resolver unifies features across every package the invocation
   builds: `persia-cli` turns `internal` on and `persia`'s own tests `test-hooks`, so the one `persia` the doctests
   link has `persia::internal` public (checked: a sample calling `persia::internal::pack_path` fails the scoped run
   with E0603 and passes the workspace run). So CI's test job (and `just test`) runs `cargo test -p persia-docs`
   after `cargo test --workspace`, which still runs the doctests too. A `#[doc(hidden)]` item compiles in both, so
   the repo check of 3 also refuses names in the samples.
3. **Repo checks** (`xtask/src/repo_checks/guides.rs`, `includes.rs`). `persia_includes_nothing_outside_its_directory`,
   now `published_crates_include_nothing_outside_their_directory` (item 6): no `include_str!`, `include_bytes!` or
   `include!` (any of its three delimiters) and no `#[path = "..."]` module attribute in a `.rs` file under a
   published crate's directory (item 6) names a path outside that directory, resolved against the naming file's
   directory and normalized lexically; an argument that is not a plain string literal is refused, as it cannot be resolved.
   `guide_samples_are_doctests_of_the_public_api`: the module is wired, every page it lists exists and has a Rust
   sample, and no sample names `persia_engine`, `persia::internal`, `QueryLimits` or `Filter::from_json`.
4. **Which blocks are samples: the ones rustdoc runs** (ROADMAP 10.1.43). The check reads a fence as rustdoc does
   (`doctest` in `xtask/src/repo_checks/guides.rs`, a port of rustdoc 1.99's info-string tokenizer and of
   `LangString::parse`'s Rust rule on stable): Rust when the info string has no word, or has `rust`, or a rustdoc
   attribute (`no_run`, `ignore`, `ignore-*`, `should_panic`, `compile_fail`, `test_harness`, `standalone_crate`)
   before any other word; an `edition*` word sets the edition and makes nothing Rust (`edition2021,json` is not a
   doctest); `{.class}` and `{key=value}` attributes are no words; never when the tokenizer
   fails. A table of 67 info strings with what this toolchain's rustdoc did with each (`rustdoc --test --test-args
   --list`) is its unit test. One finding: an Expressive Code title outside braces (`rust title="src/main.rs"`)
   stops rustdoc's tokenizer at the `=`, and rustdoc then runs no doctest of the block (it only warns), so a page
   cannot use that form for a sample. Pages are found only from `#[doc = include_str!("...")]` lines outside
   comments.
5. **No guide names an item the snapshot lacks** (ROADMAP 10.1.41). `guides_name_only_the_public_api`
   (`xtask/src/repo_checks/guide_api.rs`) reads every page under `website/src/content/docs/guide/`, and by every rule but the sample one the site's
   other pages (`website/src/content/docs/*.md(x)`), against
   `crates/persia/public-api.txt`: a `persia::` path (`use` groups expanded) must be the path of a `pub` line of the
   snapshot, or a standard trait's method (`default`, `from_str`, `clone`, `from`, `to_string`) of a type the snapshot
   lists that `impl` for; a path whose first segment is a type `persia` exports (`Collection::search`,
   `Filter::from_json`), in prose or code, is read as `persia::` plus that path; no lower crate (`persia_engine`,
   `persia_blob`, `persia_format`, `persia_storage`, `persia_analysis`) is named, and no word of code (an inline span
   or a fenced line) is one of the never-public engine types of item 3 or those guides had called (`CollectionViews`,
   `QueryLimits`, `RelaxPlan`, `QueryCompiler`, `SimFile`, ...). A block the site shows as Rust must be on a page
   `guides.rs` runs, and on such a page every block rustdoc reads as Rust must run. Pages that describe the engine on
   purpose (the architecture, the file format, ranking internals) mark each such part between
   `<!-- engine-internals -->` and `<!-- /engine-internals -->` (MDX: `{/* engine-internals */}` and
   `{/* /engine-internals */}`), whose first line says in prose that it names engine internals. Inside those parts only the
   engine-crate and engine-type word rules and the paths by type name are skipped: a `persia::` path is still
   checked against the snapshot, except `persia::internal` and the paths under it (the hidden layer, named there as
   an internal); an unclosed, nested or unannounced part fails. Paths may start with `::` and have blanks around
   `::`, and inline code is every backtick span and `<code>` element. The status sentences
   `website/src/status.mjs` puts into pages (`%%TOKEN%%`) are checked by `website/src/status.test.mjs`, which reads
   the same snapshot for the calls it names (run by `website.yml`'s build job, ROADMAP 10.1.52, which also runs on a
   change to the snapshot or to any other file outside `website/` that `status.mjs`, `progress.mjs` or the node
   tests read: the engine sources, `crates/persia/src/lib.rs` and `internal/blob.rs`, `persia-blob`'s `lib.rs`,
   `persia-analysis`'s `registry.rs`, `Cargo.toml`, `ROADMAP.md` and `PROGRESS.md`; `website/src/paths-filter.test.mjs`
   scans the website's code for the path forms it lists and fails when one names a file outside the `pull_request`
   paths filter, when a file-system call's path is in none of those forms, or when the `push` list differs from it;
   the scan is static and does not follow variables, so a path that reaches one of the bases it trusts through a
   variable is not seen). A
   method named on a value (`page.next_cursor()`) and a renamed import
   (`use persia as p; p::internal`) are not resolved: the check does not type the text, and rustdoc compiling the
   samples (run alone, `cargo test -p persia-docs`) refuses those that name nothing public.
6. **The include check covers every published crate** (ROADMAP 10.1.53). `persia-engine`'s integration tests
   included 11 committed fuzz seeds from `fuzz/corpus/`, which the engine's package would not ship. They now read
   copies under `crates/persia-engine/tests/fixtures/fuzz_seeds/<target>/<name>` (a few hundred bytes in all;
   `binary` by `.gitattributes`' `**/tests/fixtures/**`), and `fuzz_seed_copies_equal_the_corpus`
   (`xtask/src/repo_checks/includes.rs`) requires each copy, in any member's `tests/fixtures/fuzz_seeds/`, to be
   byte for byte its `fuzz/corpus/` file: the corpus stays the source (cargo-fuzz reads it, and the tests check the
   seeds it runs), so a seed changed or removed there fails until its copy follows. `persia-format`'s two seed
   tests (`frame_props.rs`, `container_header_props.rs`), which read their 14 seeds at run time rather than
   including them, read copies under `crates/persia-format/tests/fixtures/fuzz_seeds/` the same way (about 80 KB,
   the container headers' full slots). Copies rather than moving the
   tests into a never-published crate as item 1 did: they test engine internals (`Document::decode`,
   `Cursor::from_token`, the query compiler's property test), which a crate depending on `persia` cannot reach, and a
   second never-published crate depending on `persia-engine` would be a new edge for three tests. The include check,
   `published_crates_include_nothing_outside_their_directory`, runs on every crate meant to be published, read from
   the manifests: each member of the root workspace (`members`, `dir/*` expanded) unless its own manifest writes
   `publish = false` (or `publish = []`). A crate inheriting `publish.workspace = true` is held back only by the
   workspace's `false` of today and is checked; `persia-docs`, `persia-testutil` (a dev-dependency only) and
   `xtask` (repo tooling) write `false` themselves; `fuzz/` is its own workspace. A new crate is checked unless its
   manifest opts out in the same way. What this leaves open, ROADMAP 10.1.55: the check reads compile-time
   includes only, and two gaps of the same kind remain. `persia-testutil` is a path-only dev-dependency of
   `persia-engine`, which `cargo package` strips, so the engine tests that use it (`relax_zero_results.rs`,
   `relax_quality.rs`) do not build from the engine's package; and tests of published crates read files outside
   their directory at run time (the golden files under `tests/fixtures/` of the root, among others).
7. **A sample shown with a fixed path equals a doctest** (ROADMAP 10.3.3). The README's quickstart opens
   `app.persia` in the working directory, so it pastes into a fresh `cargo new` with `persia` as its one
   dependency. It is not a page of `crates/persia-docs`: as a doctest it would write `app.persia` into that crate
   and fail its second run (`create_collection_json` refuses an existing collection), and a doctest cannot move to
   a temporary working directory (merged doctests share one process, so `set_current_dir` would race the others).
   A temporary directory in the README itself would make the user add `tempfile` and lose the file the sample
   says it creates. So `shown_samples_equal_a_doctest` (`xtask/src/repo_checks/samples.rs`) requires the shown
   block to equal a twin, a Rust block rustdoc runs on a page `crates/persia-docs` lists, once the twin is read as
   rustdoc shows it (`##` shows `#`, a hidden `# ` line is dropped), its one line binding `dir` from
   `tempfile::tempdir()` (hidden or not) is dropped, and its one `dir.path().join("app.persia")` is written
   `"app.persia"`. Nothing else may differ: a hidden line other than a comment or that binding is refused (it
   would be code the shown page lacks), so is a `dir` left after the rewrite, and the `toml` block the page shows
   before the sample must be there (both pages require it: without it the sample does not paste into a fresh
   crate) and be the twin page's first. The README's twin is the getting-started guide's first sample,
   which that page already calls the README quickstart in a temporary directory, so the two cannot drift apart
   (the README's `main` now returns `Result<(), Box<dyn std::error::Error>>`, as the guide's does). CI runs the
   check in the test job's `cargo test --workspace` and the twin in its `cargo test -p persia-docs`.
8. **The landing page's sample is the README quickstart, checked the same way** (ROADMAP 10.1.51).
   `website/src/content/docs/index.mdx` shows a `rust title="src/main.rs"` block, which rustdoc does not collect
   (item 4), opening `app.persia` as the README does. A title rustdoc reads (Expressive Code also takes one from a
   first-line `// src/main.rs` comment) would not be enough: run as shown, the fixed path has item 7's problem, and a
   temporary directory on the page would change the hero. So the hero shows the README's program and its `toml`
   block, line for line, and item 7's check holds it to the same twin, the getting-started guide's first sample: the
   landing page, the README and that guide are one program, which runs as a doctest. (The landing page first kept
   a shorter program of its own, with its own twin in a `#[cfg(doctest)] mod samples` of `crates/persia-docs`; the
   #141 review chose one program over two twins.) The check is in the Rust workflow (`ci.yml`, no paths filter), not
   `website.yml`, whose paths filter would skip a change to the README alone.

## Amendment (2026-11-28): a search timeout on `SearchRequest` (ROADMAP 10.1.44)

The engine stops a search at a deadline (SPEC §7.3, ROADMAP 7.6.2), but the facade had no way to give one: only a
dropped async future stopped a running search. The request now takes one, in both of its forms:
`SearchRequest::timeout(Duration)` and the request JSON's `timeout_ms` (SPEC §7.1.4), the engine's
`QueryRequest::with_timeout`, which both lower to.

1. **A timeout, not a deadline instant.** A `std::time::Instant` means something only on the clock that made it, and
   the database's clock can be injected (the `OpenOptions::clock` test hook, whose `ManualClock` instants are offsets
   of its own start): an `Instant::now() + d` a caller computed would be compared with another clock's instants. A
   wall-clock deadline (epoch milliseconds) would follow clock steps. JSON, a future server's header (gRPC sends a
   timeout too) and a C call carry a duration as it is. So the request says how long the search may run, and the run
   turns that into the engine's deadline: it reads the clock once, before anything else it does (compiling, the
   views), and adds the timeout with checked arithmetic.
2. **The clock is the database's.** It is the monotonic clock the commit policy reads, the system's unless a test
   injects one; the facade now gives it to every search as the engine's budget clock (`RunOptions::budget_clock`), so
   the timeout and the relaxation budget read one clock (before, the budget read the system clock even under an
   injected one; with the system clock nothing changes). Tests inject a clock that moves at each read, so a timeout
   passes at a chosen check with no sleep (`crates/persia/tests/search.rs`,
   `a_search_past_its_timeout_fails_at_the_next_check`).
3. **Its values.** `timeout_ms` is read as `limit` is: an integer of at least 0, no fraction or exponent, `-0` an error
   of its own, and nothing above `u64::MAX` (an error, as JSON gives no larger integer exactly). `0` is not refused: it
   has passed at the first check, so the search fails there, which is what a caller handing on the rest of a deadline
   of its own needs (an exhausted budget is a deadline error, not an invalid request). There is no upper bound, as a
   bound would be arbitrary: an end the clock cannot represent is no end (`Duration::MAX` included), never a panic. A
   misspelt key is an unknown key, refused like any (`INVALID_ARGUMENT`). The setter keeps its last call.
4. **The code is `CANCELLED` (15).** Item 7's code already reads "cancelled or ran past its deadline". A synchronous
   search has no other interrupt (only a dropped async future cancels, and its error reaches no one), so the code
   alone tells a caller what happened, and the message says which. A `DEADLINE_EXCEEDED` code of its own would add a
   number to the C ABI table (`docs/sdk/c-abi.md`) and `ErrorCode::ALL` for no case a caller could not already tell
   apart.
5. **Relaxation.** The timeout is an error at every step, L0 and L5 included, as SPEC §7.6 has the deadline: it never
   turns into a truncated or early relaxed page, which is what `budget_ms`, the softer limit, does. The engine reads
   both through one check, the timeout as a second deadline beside one a caller of `RunOptions::deadline` gives (the
   first to pass stops), so the cascade's test for "the budget passed, not the deadline" sees the timeout as a
   deadline.
6. **Async.** An `AsyncCollection::search`'s timeout runs from when its job starts on the pool, as a
   `Collection::search` called on that thread, not while it waits in the queue. A timeout that counts the queue is
   left open (a new ROADMAP leaf, if a caller needs it). The timeout is not part of a cursor's request fingerprint
   (ROADMAP 10.1.24): it does not change the ranking.

## Amendment (2026-11-28): the block cache on `OpenOptions` and its counters (ROADMAP 10.2.5)

The engine reads every segment of a database through one cache of decoded blocks (SPEC §10.6), given at the open
(`DatabaseOptions::block_cache`, `ReadOnlyOptions::block_cache`). An earlier wave gave the facade a first form of it,
`OpenOptions::block_cache_bytes(u64)`, `Db::block_cache_stats` and `BlockCacheStats`, without deciding its bounds,
whether a cache can be shared, or what the counters promise. This amendment decides those. The public surface does
not change: no line of `crates/persia/public-api.txt` is added or removed.

1. **The form is a size, `OpenOptions::block_cache_bytes(u64)`.** The name follows `memtable_bytes`. The type is
   `u64`, not `usize` as `memtable_bytes` is: the engine's capacity and every counter of `BlockCacheStats` are `u64`,
   so the size set is the `capacity` read back on every target, and a C binding passes a fixed-width integer
   (ADR-0018). The engine's `BlockCache` stays on no list of item 2: it is a handle with behaviour (item 1), and a
   size is all a caller of one `Db` can say about it.
2. **Every size is accepted; none is refused or clamped.** `validate()` refuses the settings that have no useful
   meaning (`memtable_bytes(0)` would flush a segment at every write), and keeps the ones that have one
   (`merge_threads(0)`, a zero `idle_flush`). A size of 0 has one: a `Db` that keeps no decoded block, each read
   decoding and checking what it reads, which is the least memory a `Db` can run in and what a caller measuring an
   uncached read asks for. It is exact since this leaf: the engine kept an item that costs no byte in a cache of
   capacity 0, and no longer does; and since such a cache has nothing to look up, its reads do not take the
   cache's lock, on which the readers of a `Db` would otherwise all queue for nothing. A large size needs no bound
   either. The open reserves nothing (the cache grows as
   blocks are read), a size above what the segments decode to only means nothing is evicted, and the cache counts in
   `u64` with saturating arithmetic, with no conversion to `usize`, so `u64::MAX` overflows nothing on a 32-bit
   target either. A bound would be an arbitrary number that a machine with more memory makes wrong.
3. **One cache per `Db`, and no cache handle in this leaf.** Each open makes its own, also the read-only opens of
   one file and the `Db`s of several files: they never share the per-process cache (`BlockCache::shared`) or each
   other's, so neither evicts the other's blocks, and their sizes add up. Sharing one budget among several `Db`s
   would need a facade handle (a `persia` type with a constructor, a lifetime and a place in `OpenOptions`, and the
   same in the C ABI, Go and TypeScript, ADR-0018), which item 1 allows and this leaf does not add. Whether the
   server needs it is not decided here. ROADMAP 11.4.7 asks for "one `BlockCache` for all the server's segments,
   sized by a flag", with hit and miss counters, and the server may depend on `persia` alone (`cargo xtask
   check-deps`). If a server process serves one database, that is this option on its one `Db`, and its metrics are
   `Db::block_cache_stats`. If it opens several (SPEC §11.1 makes each shard an independent database, and §11.2
   leaves open whether a reader or a co-located router holds several; §12.2 is a sketch, and `persia-server` is
   not written), it has as many budgets as `Db`s until the handle exists. That is M11's and M13's decision, and
   adding the handle then breaks nothing here.
4. **The default stays 8 MiB** (`BlockCache::DEFAULT_CAPACITY`), the value the engine started with. It is not a
   measured value and the documentation says so; ROADMAP 15.2.4 measures one and may change it.
5. **The counters.** `BlockCacheStats` is a `#[non_exhaustive]` struct of five `u64` fields, so a counter can be
   added. `hits` and `misses` count since the open and nothing resets them: a metrics scraper wants monotonic
   counters, and a reset would lose reads between two scrapes. `entries` and `bytes` are gauges of what the cache
   holds at the call, and `capacity` is the size. They are the open's own and in memory only: a `Db` opened again
   starts from an empty cache and zero counters (the cache has no state on disk, SPEC §10.6). A `Db::refresh` keeps
   the cache, its size and its counters, and the entries of a segment leave when the refresh replaces it. That is
   the contract. Which segments a refresh replaces is not: today the facade's refresh is a new read-only open
   swapped in (ADR-0060), so it replaces every segment, also when it finds nothing new, and the reads after it
   decode their blocks again. For a reader that refreshes on a timer (SPEC §11.4) that is a cache emptied at every
   refresh, a defect of the implementation that the documentation names as such and no test pins. ROADMAP 6.6.13
   (refresh the documents in place, with the engine's `ReadOnlyDatabase::refresh`) removes part of it. That refresh
   keeps the segments that did not change, and so their entries, when it finds nothing new and when it takes what
   is new incrementally; when it reloads in full it opens every segment again, as today (ADR-0060 item 4: a commit
   that flushed records the reader had replayed from the WAL, a dropped collection, a changed schema, another
   history at the path). So 6.6.13 removes the emptying at each poll that falls between the writer's commits, not
   the one at each flush commit that a reader following the WAL meets: that one is ROADMAP 6.6.14's (an incremental
   refresh across a flush of replayed records). The cost of neither is measured here.
   `block_cache_stats` stays fallible (`ErrorCode::Closed`), as the other calls that read a database's state are:
   in Rust `close` consumes the handle, so the error is for the bindings, whose handles outlive a close (ADR-0018).
6. **Tests** (`crates/persia/tests/block_cache.rs`): a size of 64 KiB evicts and stays within it while the default
   keeps the same reads; 0 and `u64::MAX` open and behave as item 2 says; two `Db`s do not move each other's
   counters, read-write or read-only, on one file or two; a read-only `Db` counts its reads in a cache of the size
   it asked for; a refresh keeps the size and the counters, counts the reads after it in the same cache and holds
   each block once (asserted so that it holds whether or not a refresh keeps the segments it already has); a
   reopen behaves as item 5 says.

## Amendment (2026-11-28): published crates' tests ship with their package (ROADMAP 10.1.55)

Continues item 6 of the 2026-11-27 amendment (the include check, ROADMAP 10.1.53), which left two gaps of the same
kind: the include check reads compile-time includes only, while `persia-engine`'s `relax_zero_results.rs` and
`relax_quality.rs` need `persia-testutil`, a never-published path-only dev-dependency that `cargo package` strips, and
the golden files of SPEC §15 lived under the repository root's `tests/fixtures/`, which tests of `persia-format`,
`persia-storage`, `persia-blob`, `persia-engine` and `persia-cli` read at run time through
`env!("CARGO_MANIFEST_DIR")` and `../../`. Decided, before any `publish = false` is flipped (none is in this change):

1. **The two relax suites move to a never-published crate, `crates/persia-engine-tests`** (`publish = false` written
   in its manifest, as `persia-docs` and `persia-testutil` do), verbatim: the same cases, seeds, baseline
   (`tests/relax_quality/baseline.txt`) and `slow` gating, run by `cargo test --workspace` as before and alone by
   `cargo test -p persia-engine-tests`. Its dev-dependencies are `persia-engine`, `persia-analysis`,
   `persia-storage` (the registry and the simulated container file the suites drive the engine with) and
   `persia-testutil`; the engine no longer has a dev-dependency on `persia-testutil`. The alternative, moving
   `persia_testutil::synthetic` into the engine behind an off-by-default feature its own dev-dependency on itself
   turns on, was not taken: it ships 550 lines of corpus and query generators in the published engine, adds a
   self-dependency the engine does not have today, and leaves `persia-testutil` empty; the suites use only the
   engine's public API, so a crate beside the engine runs them unchanged, and the generators stay where the
   benchmark harness and the synthetic scenarios (`benches/`, `tests/synthetic/`) can share them. Item 6's reason
   against a second never-published crate (three seed tests of engine internals) does not apply to these two: they
   reach nothing `pub(crate)`. `xtask check-deps` lists the crate (`ALLOWED`) and the no-async walk includes it
   (`EMBEDDED`), as for `persia-docs`.
2. **Each golden family lives in the crate whose tests own it**, under `crates/<owner>/tests/fixtures/<family>/v<version>/`
   (SPEC §15 now names the owners: `format` in `persia-format`; `manifest`, `tombstones`, `wal`, `segment`,
   `database` in `persia-engine`; `blob-manifest`, `blob-pack`, `blob-lease` in `persia-blob`; `local` in
   `persia-storage`). Every file moved by `git mv` with no byte changed (each a 100% rename), `cargo xtask fixtures`
   writes and checks `crates/persia-format/tests/fixtures/format/v<major>.<minor>/`, the `PERSIA_WRITE_*_FIXTURES`
   switches write beside the tests that read them, and the `database_open` fuzz target includes the golden database
   at its new place. The option of keeping the root as the source with copies in every reader (about 600 KB of
   duplicates, and a generator that refreshes copies) was not taken; moving the tests into a never-published crate
   was not either, as SPEC §15 says the owning crate's tests check the files and these tests check their own crate.
3. **Two cross-crate readers read byte-equal copies**: `persia-storage`'s `container.rs` opens the six `format/v1.0`
   containers (about 100 KB) from `crates/persia-storage/tests/fixtures/format/v1.0/`, and `persia-cli`'s
   `segment.rs` tests read `basic.pseg` and `basic.schema.json` (about 20 KB) from
   `crates/persia-cli/tests/fixtures/segment/v1.0/`. `fixture_copies_equal_their_owners_file`
   (`xtask/src/repo_checks/packages.rs`) requires every file under a member's `tests/fixtures/<family>/`, for a
   family another crate owns (`FAMILY_OWNERS`), to equal the owner's file byte for byte, every owner to hold its
   family, and no golden file to be under the root's `tests/fixtures/`. The fuzz seed copies keep their own check.
4. **Two repo checks close the gaps for good** (`packages.rs`, run by `cargo test -p xtask` as the include check is).
   `published_crates_read_nothing_outside_their_directory_at_run_time` refuses, in every source file of a published
   crate (the manifests decide which, as in item 6), a `..` component in a string literal of the statement that
   names `CARGO_MANIFEST_DIR` or `std::env`'s `current_dir(` (`.join("../x")`, `concat!(env!(..), "/../x")`,
   `format!("{}/../x", env!(..))`, `current_dir()?.join("../x")`: the two are the same directory under `cargo test`),
   a `.parent(` or `.ancestors(` call in such a statement (`Path::new(env!(..)).parent()`,
   `current_dir()?.ancestors()`: a climb with no `..` literal; the `Command::current_dir` setter, written
   `.current_dir(`, is not one), and a literal starting with `../` handed to `Path::new`, `PathBuf::from`,
   `File::open`, `File::create` or any `fs::` call (`cargo test` runs a crate's tests in its directory, so `../`
   leaves it); a `../` or a `.parent(` in a message or a comment is not a read. The rule is per statement and
   conservative within it: a `.parent(` on a descendant of the root in the same statement
   (`Path::new(env!(..)).join("tests/x").parent()`) is refused too, and goes in a statement of its own.
   `no_published_crate_has_a_dev_dependency_that_is_never_published` reads each published crate's
   `[dev-dependencies]`, resolves `x.workspace = true` through the root `[workspace.dependencies]` and a `path`
   against the crate's directory, and refuses a member whose own manifest writes `publish = false`. Both have unit
   cases per spelling and are shown not vacuous on the real tree (`xtask` reads the root; `persia-engine-tests`
   depends on `persia-testutil`).
5. **What this does not do.** It flips no `publish = false`, and it does not run `cargo package` in CI: the two checks
   and the include check are the static form of "the package builds its tests". A `cargo package` dry run per
   published crate is the dynamic form, for the leaf that flips the first `publish`.

## Amendment (2026-11-28): every public item has a doctest (ROADMAP 10.3.1)

"Every public item" is the surface `crates/persia/public-api.txt` records (the snapshot amendment above): 510 `pub`
lines at this writing, 62 types, 221 methods and functions (71 of them `&self`-only, 56 of those getters under item
2, so 227 items carry a block of their own), 87 fields, 128 variants and variant fields, 12 associated constants,
beside 588 `impl` lines. Re-exported items (from `persia-engine`, `persia-blob`,
`persia-format`, `persia-analysis`) are part of it; their docs live in the defining crate. The policy, mechanical so a
check can apply it, and the check:

1. **A doctest is a fenced Rust block rustdoc runs, in the item's own docs.** The fence is read as the guides
   amendment's item 4 reads one (the tokenizer moved from `xtask/src/repo_checks/guides.rs` to `xtask/src/fences.rs`,
   which the guide checks and this one share): Rust when the info string has no word, `rust`, or a rustdoc attribute
   word before any other; it runs unless `ignore`, `ignore-*`, `no_run` or `compile_fail` is among the words. `text`,
   `json`, `toml` and `ignore`d blocks do not count, and neither does `no_run`: nothing in the surface needs a block
   that compiles but may not run, and an item that cannot run one belongs on the exemption list of item 5, with its
   reason, rather than behind a word that hides it. A re-export's own `#[doc]` (the `pub use` line's) is not read:
   the block is on the item in its defining crate, where `cargo test -p <crate> --doc` runs it.
2. **Which items carry a block of their own.** A struct, enum, union, trait, type alias, free function, free
   constant, static and macro, and a **method that is not a getter**. A **getter** is a method whose only parameter
   is `&self` (a shared borrow of `Self`, with or without a lifetime) and whose return type is not a `Result` or a
   `JobFuture`: `Db::path(&self) -> &Path`, `Collection::durability(&self) -> Durability`,
   `BlobRef::size(&self) -> u64`. A method taking `self` by value (`ErrorCode::as_str(self)`, `Db::close(self)`),
   `&mut self`, or any other parameter is not one, and neither is a `&self` method that may fail or starts a job
   (`Db::commit(&self) -> Result<()>`, `Db::refresh`, `Collection::schema(&self) -> Result<CollectionSchema>`,
   `Db::block_cache_stats`, `AsyncDb::commit(&self) -> JobFuture<()>`): each carries its own block, however small.
   The rule reads the signature only, from rustdoc's JSON: the one input, and the return type's `resolved_path` as
   the source wrote it, whose last segment `Result` (`persia::Result`, `core::result::Result`, `io::Result`) or
   `JobFuture` makes the method no getter; the outermost type only (`Option<Result<..>>` would be a getter's, none
   exists), not the rendered text. (The first form of this rule read `&self` alone; the review of the leaf narrowed
   it, as it made `Db::commit` and `Db::refresh` members their type's block covers.)
3. **Which items the owner's block covers.** A getter, a field, a variant, a variant's field, an associated constant,
   an associated type and a trait's items are covered by the block of the item they belong to: the type (for a
   variant's field, its variant or its enum), the trait. Their own block, when they have one, counts too. A module
   is a namespace: the items in it are checked, the module needs no block. An `impl Trait for Type` line names no
   item and needs no block; the type's covers it. So a type's block is required to exercise it, and reaches every
   plain member: `ErrorCode`'s block covers its 15 variants and `ALL`; `Explanation`'s its variants and their fields.
4. **Where the check runs: `cargo xtask public-api`, in both modes** (`xtask/src/public_api/doctests.rs`). The
   renderer already walks rustdoc's JSON for every line of the snapshot, following each re-export into the defining
   crate's JSON; it now records each item it lists with its `docs` string, its kind, whether a method is a getter,
   and its owner (`Surface::items`), and the check applies items 1 to 3 to that list. The command fails, with or
   without `--check`, listing each item that lacks a block by its `public-api.txt` path and kind
   (`persia::Db::close (method)`, sorted by path), before it reports the snapshot. The list cannot be short of the
   listing: `surface()` fails unless the items recorded are as many as the listing's lines that name one (every line
   but an `impl` line and a `pub use` line of a crate outside the rendering), so a renderer arm that lists a kind of
   item without recording it fails the command rather than passing the check vacuously. Here and not in a crate's
   test or a `cargo doc` line: the items are exactly the ones the snapshot lists (hidden items are not in the
   JSON, the features are the snapshot's), from JSON this command already builds, so the check costs no second
   rustdoc run and lands where the snapshot is gated, CI's `repo-checks` job and `just repo-checks`. A crate's own
   test could not see the surface across crates without running rustdoc itself. The doctests run where every
   doctest runs: `cargo test --workspace` in CI's `test` job, and `just miri` for `persia-format`'s and
   `persia-blob`'s (item 6).
5. **Exemptions** are `EXEMPT` in `doctests.rs`, `(path, reason)` pairs; the list is empty at this writing. Every
   item of the surface carries or is covered by a block, including `JobFuture` (its docs poll it with a no-op waker)
   and the `#[non_exhaustive]` response types (`Explanation` and its parts, `Correction`, `FacetCounts`, `Hit`,
   `Relaxation`, `SearchResponse`), which a doctest reaches through a search since no other crate can build them. An
   entry that names no listed item, or one that is covered without it, is stale and fails the check, so the list
   cannot outlive its reason; each entry also carries a comment, and is recorded here.
6. **What was added**: 102 doctests, one per item the policy found without one: 92 in `persia-engine` (the schema
   types and their setters, `CollectionSchema::to_json`, `Document` and its methods, `Filter`, `FilterValue`,
   `Durability`, the sort and facet types, `Correction`, `RelaxOptions::disabled`, `from_json` and `validate`,
   `Explanation` and its six parts), 7 in `persia`
   (`Blob`, `BlobReader`, `Hit`, `Relaxation`, `SearchResponse`, `PutBlobOptions::expected_size`,
   `ResumeToken::new`), 2 in `persia-format` (`BlobRef`, `BlobId::from_bytes`), 1 in `persia-analysis`
   (`BuiltinAnalyzer`). The `persia-format` ones are value-level (no file, no clock), as `just miri` runs that crate's
   doctests under Miri; `persia-blob` needed none. The engine's response-type doctests open a `Database` on a
   `SimFile`, in memory. No doc was shortened or weakened to pass, and `public-api.txt` did not change: docs are not
   in the listing.

## Amendment (2026-12-15): `RelaxOptions`, `FacetCounts` and `FacetValue` are `#[non_exhaustive]` (ROADMAP 10.5.35)

The amendment of ROADMAP 10.1.16 made five re-exported schema structs (`TextOptions`, `KeywordOptions`,
`RankingConfig`, `RelaxationConfig`, `StaticRank`) `#[non_exhaustive]` with one consuming setter per field. Three
re-exported search types of item 2 were left buildable by a caller's struct literal, as the snapshot's mark of
ROADMAP 10.5.33 showed: `RelaxOptions`, `FacetCounts` and `FacetValue` (item 5 of the doctest amendment listed
`FacetCounts` among the `#[non_exhaustive]` response types; it was not, until now). SPEC §6.2.3 may add a relaxation
setting, and facet results may grow (range facets, a count of the other values, a truncation flag); after 1.0 each
new field of a buildable struct would be a major release. Decided before 1.0, as one declared break of `persia`:

| Item | Decision |
|---|---|
| `RelaxOptions` | **`#[non_exhaustive]`**, with one consuming setter per setting, named after its field and taking the plain value, which it sets to `Some`: `RelaxOptions::default().enabled(false).fill(true)`. A setter checks nothing: `validate` checks the ranges and the levels, and `RelaxPlan::new` checks them again on the merged settings. The fields stay public to read and to assign, so `None` clears a setting. `RelaxOptions::disabled()` stays. |
| `FacetValue` | **`#[non_exhaustive]`**, with `FacetValue::new(value: impl Into<Vec<u8>>, count: u64)`, for a caller that builds the values it expects of a search. |
| `FacetCounts` | **`#[non_exhaustive]`**, with `FacetCounts::new(field: FieldId, values: impl IntoIterator<Item = FacetValue>)`, in the order given. Neither constructor checks the invariants a search's counts hold. |
| `BuiltinAnalyzer` (`persia-analysis`) | **Kept** buildable: its name and version are what it is, and the semver check of ROADMAP 10.5.33 fails a field added to it unless the break is declared. |

A `compile_fail` doctest on each of the three shows a struct literal failing outside `persia-engine` (error
`E0639`). The snapshot `crates/persia/public-api.txt` shows the three as `#[non_exhaustive]` and lists the setters
and constructors. The maintainer chose the setter form and the constructor signatures on 2026-12-15.

## Amendment (2026-12-22): the run-time read check follows a root's binding (ROADMAP 10.1.69)

Item 4 of the amendment of ROADMAP 10.1.55 made `published_crates_read_nothing_outside_their_directory_at_run_time`
read one statement: a path bound from `CARGO_MANIFEST_DIR` or `current_dir()` in one statement and climbed in a later
one (`root.pop()`, `root.parent()`, `root.join("../x")`) was not refused, and its advice to put a `.parent(` on a
descendant of the root in a statement of its own was the way around the check. The check now follows the name a root
statement binds (`let root = ...`, also `let mut root` and `let root: T`) to the end of its block, or to a `let` that
binds the name again (one in a nested block shadows it to that block's end only): a later statement that names it
and climbs (a `..` literal, a `.parent(`, `.ancestors(` or `.pop(` call; in a string, a format capture such as
`"{root}/../x"` names it) is refused too, and `.pop(` joins the climbs refused in the root statement itself. A `..`
in a `//` comment is not read, in the root statement too. It does not follow the data flow: a binding made from the
root's (`let p = root.join("x")`) is not followed. A test that needs a directory of the crate joins it from the root.
No statement of the tree is refused: in the published crates the check follows five bindings of a root
(`persia-cli`'s `src/segment.rs`, `persia-engine`'s `tests/unicode_tables_report_open.rs`, `persia-format`'s
`tests/container_header_props.rs` and `tests/frame_props.rs`, and `before` in `persia`'s
`tests/backup_relative_dest.rs`) and `restored` there, bound to the result of `set_current_dir(`, which the
`current_dir(` match also finds; none of them is climbed.

## Amendment (2026-12-24): the committed seq is public (ROADMAP 13.0.4)

The server returns `manifest_seq` on every response (SPEC §12.2), and `persia-server` may use `persia` and
`persia-proto` (`cargo xtask check-deps`), where the only way to that seq was the hidden test hook
`Db::committed_seq` of item 3. The owner decided on 2026-12-24 (part 32, decision 4) to make it public:

1. **`Db::committed_seq(&self) -> Result<u64>`** joins the surface, with the hook's name and signature, so the hook
   leaves item 3's list and its callers are unchanged. Its meaning is SPEC §8.4's: the seq of the commit the `Db`'s
   published snapshot shows, growing with every commit and never going down on one `Db`; 0 only before a
   database's first commit. `ErrorCode::Closed` is its one error, as for `block_cache_stats` (the amendment of
   ROADMAP 10.2.5, item 5): the bindings' handles outlive a close.
2. **A plain `u64`**, not a type of item 1: it is the wire's `uint64` (SPEC §12.2), a fixed-width integer in a C
   binding (ADR-0018), and a caller only compares it. The name is the SPEC's "committed seq" (§9.3, §9.5), not the
   wire's `manifest_seq`: `Manifest` stays off the surface (item 3).
3. **`Db::commit` keeps `Result<()>`.** A seq read after a commit is at least that commit's, which is what a
   `min_seq` needs (SPEC §12.2); returning it would break `commit`'s signature in `Db`, `Collection` and the async
   handles for no caller.
4. **`AsyncDb::committed_seq`** is its synchronous form: ADR-0064's amendment of the same day (ROADMAP 13.0.4),
   item 4, which applies item 13 of that ADR's amendment of ROADMAP 10.1.26.
5. Additive: two lines of `crates/persia/public-api.txt`, a minor release (`docs/stability.md`); each with a doctest
   (the amendment of ROADMAP 10.3.1). Tested in `crates/persia/tests/maintenance.rs` (exact values with
   `hold_maintenance`, read-only before and after a refresh), in `async_calls.rs` (no job queued), and in a unit
   test of `crates/persia/src/db.rs` (`Closed` after a close, read-write and read-only, on the state both `Db` and
   `AsyncDb` read: both closes take their handle, so no caller can ask afterwards). `docs/sdk/c-abi.md` says when it gets a C form.

## Amendment (2026-12-25): storage failures are not a caller's codes (ROADMAP 13.0.22)

The server shows a status's embedded message by its code alone (SPEC §12.2 "Errors", ADR-0079 item 7). The mapping
by kind of item 9 gave two of the codes a request causes to failures of the storage layers: a storage `NotFound`
was `NotFound`, and an `InvalidInput` of the storage or of the container was `InvalidArgument`. `persia` passes a
store no key and no range, and no collection name makes an invalid key, so neither was about the caller's input,
with one exception: a path with no file name. The owner decided on 2026-12-25 (part 33, decision D2):

1. **A storage `NotFound` is `Io`**, under an engine error and under a blob error. The classifier does not decide
   what a missing object means. A layer that knows that stored data names the object reports corruption itself
   (`is_corruption`, which the mapping asks first), as the blob store does for a chunk object its manifest names,
   and the blob store reads a missing manifest object as the blob's absence (`NotFound`), not as a storage failure.
   What a remote reader answers for a segment object it does not find is ROADMAP 12.3.1 and 13.2.5.
2. **An `InvalidInput` of the storage or of the container is `Io`**, as the format layer's already is (item 8,
   "Fallbacks"): a key, a range or an argument the engine built.
3. **The one container argument that is a caller's is refused by `persia`**: a path with no file name
   (`missing/..`) given to `Db::open`, when the open would create the file, or to `Db::backup`, when nothing is at
   `dest`, is `InvalidArgument` from the facade, before a directory or a file is created. The code is the one it
   had; the open no longer leaves the path's missing directories behind.
4. **`Collection::get_json` maps its writer's failure to `Io`**, not through `DocumentError`'s mapping: a stored
   document that does not fit its collection's schema is an invariant that did not hold, as
   `SearchResponse::to_json` already reports it. `get_struct` follows. `Collection::to_struct`, whose document is
   the caller's, keeps `InvalidArgument` and `Limit`.
5. **What does not change.** A lower layer's failure can still get another code a request causes: a container's
   `AlreadyExists` and `ReadOnly`, `Unsupported` for stored bytes this build does not read, `Limit` for a manifest
   or a segment past its size, a replay's refusals at an open. The decision is about a storage `NotFound` and
   `InvalidInput`, not a promise that every such code is about the request.
6. No signature changes and the snapshot is unchanged: a fix of behavior that contradicted `docs/sdk/c-abi.md`
   (`docs/stability.md`). A table test holds the rule (`no_storage_kind_gets_a_callers_code` in
   `crates/persia/src/error/classify/tests.rs`): no kind of the storage, container or format layers has the code
   `NotFound`, `InvalidArgument`, `Limit` or `Cancelled`.

## Amendment (2026-12-25): a collection's schema as JSON, and a create that returns it (ROADMAP 10.1.87, 13.0.23)

Item 4 promises a `persia::Result` path beside each method of a re-exported type that a caller needs. The JSON of a
stored schema had none: a caller read `Collection::schema` and called `CollectionSchema::to_json`, which returns the
engine's `SchemaError`. `persia-server`, which may name no engine type, did so for `CreateCollection` and mapped a
failure to `INTERNAL` by its text. The owner decided on 2026-12-25 (part 33, decision D3):

1. **`Collection::schema_json(&self) -> Result<String>`** is `Collection::schema` written as JSON on the facade's
   error type: every option written out, with its field ids and analyzer versions (SPEC §6.2, §8.7), the text
   `CollectionSchema::to_json` writes, for the collection the handle's name reaches at the call. It joins the JSON
   calls of item 4 and of the amendment of ROADMAP 10.1.29 (`put_json`, `get_json`, `search_json`) and is the Rust
   form of the C ABI's `persia_collection_schema` (`docs/sdk/c-abi.md`). Its errors are `Collection::schema`'s.
2. **A schema that does not serialize is `Io`.** No schema value is known to fail: the writer has no error that
   depends on a value (every key is a string, and a number that is not finite is written as `null`), and a
   create's commit wrote the same text into the manifest. The facade keeps the path and maps it itself: an
   internal invariant that did not hold (item 8, "Fallbacks"), never the `InvalidArgument` that `SchemaError`'s
   mapping gives its `Json` variant for a caller's text.
3. The other ten signatures that name an engine error type stay as item 4 and the amendment of ROADMAP 10.1.29
   left them; a path beside `CollectionSchema::evolve` is ROADMAP 10.1.80's.

A handle is a name, so the schema a caller reads after a create is that of the collection the name reaches then,
not the one the create stored: a drop, or a drop and another create, can land in between. `persia-server` answered
`CreateCollection` that way (ROADMAP 13.0.23). Decided with the above:

4. **`Db::create_collection_json_stored(&self, json: &str) -> Result<(Collection, String)>`** is
   `Db::create_collection_json` that also returns the JSON of the schema the call stored, the text of item 1. It
   is built inside the create's write, under the writer's mutex, from the snapshot the create's commit published,
   before any other write can run: a drop of the collection, another create of its name or a later change of its
   schema does not alter what the call returned. Its errors are `create_collection_json`'s; a text that does not
   serialize (item 2), or a collection that is not in the snapshot its create published, is `Io` after the commit
   and leaves the collection created.
5. **A tuple, and the JSON form only.** The pair is the handle `create_collection_json` returns and a `String`:
   no new type. It is the first tuple a function of the surface returns, and a tuple cannot grow: a call that
   returns more is a new call. The typed `create_collection` gets no such form: the engine stores the
   `CollectionSchema` it is given, unchanged, so its caller holds the stored schema already.
6. **What holds the placement.** No test fails when the text is built after the write returned: the tests order
   their calls on a pool of one thread, where nothing runs between a job's write and its own later read. The
   read under the mutex is held by review and by the comment at the read.
7. Additive: four lines of `crates/persia/public-api.txt` with the async forms (ADR-0064, amended for the same
   leaves), a minor release (`docs/stability.md`), each with a doctest (the amendment of ROADMAP 10.3.1). Tested
   in `crates/persia/tests/collections.rs` and `async_calls.rs`, and through the server in
   `crates/persia-server/src/service.rs` and `tests/grpc.rs`.

## Amendment (2026-12-25): `put_batch_json`, a batch of documents as JSON texts (ROADMAP 13.0.5)

The server's `Put` receives documents as JSON texts (SPEC §12.2), and `persia-server` may depend on `persia` alone.
Item 4 offers a `persia::Result` path beside each engine-typed method a caller needs; for one document it is
`put_json`, for a batch there was none: `Document::from_json` returns the engine's `DocumentError`, which the server
cannot name (the gap ROADMAP 10.1.87 names for a schema's JSON). The owner decided on 2026-12-25 (part 33, decision D4):

1. **`Collection::put_batch_json<S: AsRef<str>>(&self, docs: &[S]) -> Result<()>`** joins the surface: `put_batch`
   of the documents the texts hold, each read with the collection's schema (SPEC §6.4.1). `&[S]` takes `&[&str]` and
   `&[String]` without a copy, as `put_batch` takes `&[Document]`.
2. **Every text is read before any document is put.** A text that is not a valid document of the schema fails the
   call with the engine's rejection under its code, and nothing is put or logged. After that the call is
   `put_batch`, with its rule: a document rejected while the batch is put (a limit of the memtable, a collection
   changed since the texts were read) keeps the documents before it (SPEC §8.2.1).
3. **One position convention.** The message of either failure starts `document N of the batch: `, with N counted
   from 0, the words and the count of the engine's `BatchRejected`. `persia::Error` carries no index of its own and
   both failures can have the same code, so the error does not say whether nothing was put or a prefix was: a
   caller that must know reads the documents back. The server's count is a floor for that reason (ADR-0079 item 8).
4. **Writability first.** A closed database answers `Closed` and a read-only one `ReadOnly` whatever the texts hold,
   as `create_collection_json` does, then a dropped collection `NotFound`, all before a text is read. `put_json`
   reads its text first and keeps doing so. An empty `docs` passes the same checks and puts nothing, as
   `put_batch(&[])`; refusing a `Put` message with no document is the server's rule, not the facade's.
5. **`AsyncCollection::put_batch_json(&self, docs: Vec<String>) -> JobFuture<()>`** is its async form (ADR-0064,
   amendment of ROADMAP 13.0.5): owned, since the job runs on another thread, and the type of
   `PutRequest.documents_json`, so the server copies nothing. The texts are read on the pool's thread.
6. **A second batch rule for JSON.** The planned bindings give a batch as one JSON array and state `put_batch`'s
   rule for it, a rejected document keeps the ones before it: `docs/sdk/c-abi.md` ("Documents"), `docs/sdk/go.md`
   (`PutBatch`), `docs/sdk/typescript.md` (`putBatch`) and `docs/sdk/README.md` (open question 3). `put_batch_json`
   refuses the whole call for a text that does not read. Which rule the array takes is decided when `persia-ffi`
   lands (ADR-0018); until then the server and the planned bindings answer one request differently, and a
   conformance scenario names the rule it expects (ROADMAP 14.1.2). Each of the four pages says so.
7. Additive: two lines of `crates/persia/public-api.txt`, a minor release (`docs/stability.md`); each with a doctest
   (the amendment of ROADMAP 10.3.1). Tested in `crates/persia/tests/api_documents.rs` (every text read first, the
   order of the refusals, a property test against `put_batch`) and `async_calls.rs` (a job of the pool, a write).
   Left as they are, each with its leaf: a text over 16 MiB is `InvalidArgument` where SPEC §6.4.1 lists the size
   under its limits (ROADMAP 10.1.88), and the texts are read with the schema the collection has before the writer
   is taken (ROADMAP 10.1.90, as `put_json`).

## Amendment (2026-12-26): `search_json_text`, a search that returns its response as JSON text (ROADMAP 13.0.6)

The server's `Search` returns the response's JSON as text, "the text `SearchResponse::to_json` writes, passed
through unchanged" (SPEC §12.2). The facade had the two halves and no call for both: `search_json` returns a
`SearchResponse`, and `SearchResponse::to_json` writes it. An async caller awaited `AsyncCollection::search_json`
and then wrote the page on its own thread, which for `persia-server` is a thread of its runtime, the ones that
serve every other call; the work is in proportion to the page (up to 10 000 hits, each with its whole document).
`get_json` has no such step: it writes its text inside its job. The owner decided on 2026-12-26 (part 35,
decision 1):

1. **`Collection::search_json_text(&self, json: &str) -> Result<String>`** is `search_json(json)?.to_json()` in one
   call: the response JSON of SPEC §7.5.2 for that search, byte for byte the text `to_json` writes, since it is
   that call. It joins the JSON calls of item 4 (`put_json`, `get_json`, `search_json`, `schema_json`). Its errors
   are `search_json`'s, unchanged, and then `to_json`'s `Io` for a broken invariant, which a response a search
   returned never meets.
2. **`AsyncCollection::search_json_text(&self, json: impl Into<String>) -> JobFuture<String>`** is its async form
   (ADR-0064, amendment of ROADMAP 13.0.6): one job of the pool reads the request, runs the search and writes the
   text, so the server's handler awaits one future and writes nothing itself, as for `Get`.
3. **The synchronous call exists for the twin.** A synchronous caller could write the two calls itself. It is
   there so that the async call has a synchronous form to be tested against, as ADR-0064 asks of every async call
   (`get_json`, `put_batch_json` and `create_collection_json_stored` each have one).
4. **No new type, and nothing parsed back.** `SearchResponse` stays the typed result and the one source of the
   text (ADR-0065, amended). How long `to_json` takes for a large page was not measured: the decision does not
   depend on the number, only on where the work runs.
5. Additive: two lines of `crates/persia/public-api.txt`, a minor release (`docs/stability.md`), each with a doctest
   (the amendment of ROADMAP 10.3.1). Tested in `crates/persia/tests/search.rs` (the text against
   `search_json(json)?.to_json()` for a dozen requests, and errors that pass unchanged, a stale cursor among them)
   and in `tests/async_calls.rs` (a search job of the pool, against the synchronous call on the same snapshot),
   and through the server in `crates/persia-server/tests/grpc/search.rs` and `src/service.rs`.

## Amendment (2026-12-30): `Db::is_poisoned` (ROADMAP 13.0.46)

A write that fails in a way that stops the writer answers with its own code (`Io`, say), and a background commit that
fails answers nobody before `close`. So a program that writes rarely, and the server's health checks, had no way to
learn of a poisoned database but to write. Approved by the owner on 2026-12-30 (part 42):

1. **`Db::is_poisoned(&self) -> bool`**: whether a failed write, sync or commit of the database or of its blob pack, or
   a write that panicked, stopped the writes of that file until the database is opened again (SPEC §8.4). Not a
   `Result`: it has no failure of its own, and `false` is the answer of a read-only `Db`.
2. **One answer for two files.** The pack stops by itself while the database keeps writing (SPEC §9.3), and what helps
   is the same for both: open it again. A caller that must tell them apart reads the code of a write.
3. **No lock.** It reads flags that the failing call sets before it returns. Asking under the writer mutex was measured
   first: it waited 286 ms beside a commit of 291 ms, and as long beside a large `put_blob` for the pack's.
4. The alternative for the server alone was to take a write's `Io` for the sign. It would miss the background commit,
   and an `Io` that poisons nothing (a read's, a refused rename's) would have failed the checks.
5. Additive: one line of `crates/persia/public-api.txt` for `Db` and one for `AsyncDb`, a minor release, each with a doctest.

## Amendment (2026-12-30): a file changed under its writer is `Conflict` or `Corrupt` (ROADMAP 13.0.26)

A database whose file was removed, moved or replaced went on acknowledging `Fsync` writes into the open file, which no
path named, and closed with success; a file cut under its writer was appended to past the cut, and the next open
refused it. Approved by the owner on 2026-12-30 (part 42); the rule is SPEC §4.5.3:

1. **Refused, not poisoned.** The writer compares the path's file with its own, and the file's length with the end of its
   frames, before the first write of an `Fsync` operation, a commit, a schema change, a merge round and a compaction. No
   write failed, so nothing is in doubt: the database goes on where it was once the file is back. Poisoning would have
   turned a `mv` that is undone a second later into a restart, and under an orchestrator (`/livez`) into a restart that
   creates an empty database where the file was removed.
2. **Two codes.** A path that names another file, or none, is `Conflict`: someone else has the database's place, as with a
   second writer or a refused refresh. A wrong length is `Corrupt`: bytes of the file are gone, or are nobody's. No new
   code: `persia_blob::Error::PackMoved` and `persia_storage::container::Error::Moved` map to the first.
3. **Not inside the container's `append` and `commit`.** A refusal between the writes of one commit would leave a part of it.
   The engine asks once, before it plans.
4. **Asked at each such write, not on a timer.** Measured on Linux (ext4 and tmpfs): about 2 µs for the path and 0.6 µs
   for the length, beside a sync of 1.2 ms at the median (ext4). `Buffered` and `Async` writes (0.8 and 3 µs) are not
   checked: their levels do not promise that the write lasts, and the commit that follows is. On Windows, which
   opens the path to read its identity, it is about 50 µs for the path (p90 89) and 6 µs for the length, beside a sync of
   3 ms at the median (p90 16): 300 rounds on the `windows-latest` runner, twice (13.0.21).
5. **A canonical path is part of an open database.** Renaming its directory, or changing the process's root, refuses writes
   though the file is intact. Accepted by the owner: following the file instead would need its path from the handle,
   which not every platform gives.
6. **The close reports it**, and what a background round was refused for is not what it reports, `Conflict` or
   `Corrupt`: its own final commit asks again and answers for the state it leaves. Any other failure of a round is kept,
   as before.

## Amendment (2026-12-31): JSON text of at most a length (ROADMAP 13.0.35)

The server compared a `Get` or `Search` response with its limit once the whole text was built, so a refused page took
the memory of the page: a search for 2 000 documents of 50 KB, refused at a limit of 1 MiB, took 258 MiB. Approved by the
owner on 2026-12-31 (part 43):

1. **`Collection::get_json_within(id, max_bytes)` and `Collection::search_json_text_within(json, max_bytes)`**, and the two
   on `AsyncCollection`. Each returns what `get_json` or `search_json_text` returns, or `Limit` when the text is longer
   than `max_bytes`. The writer stops at the first byte over, and its buffer never grows past the bound.
2. **A second bound inside the engine**, `Execution::page_bytes`: the hits of a page are most of its memory (213 of
   the 258 MiB), and they are read before a byte is written. Each document read adds a length its JSON is never below,
   from its values alone; the search stops at the document that passes the bound. It counts nothing it is not sure of, so
   it never refuses a page that fits, and the writer has the last word.
3. **The refusal does not say how long the text would have been.** Knowing it means writing it all, about as slow as
   building it (85 against 87 ms for 100 MB) for a number the caller cannot act on.
4. **The message is part of the contract**: `the JSON text is longer than the <max_bytes> bytes asked for`. A search
   request breaks limits of its own (its window, its sort keys) with the same code, and the server must tell its own
   limit from those. A code of its own was the alternative; `Limit` is what it is, and a code cannot be taken back.
5. `max_bytes` bounds the text, not the documents: `get_json_within` reads its one document whole (16 MiB of encoding at
   most), and explanations, cursors and facets of a page are held to the bound only as text.
6. Additive: two lines of `crates/persia/public-api.txt` for `Collection` and two for `AsyncCollection`.

## Amendment (2026-12-31): `17 PERSIA_DENIED` (ROADMAP 12.1.7)

`persia-storage` tells a refused credential (`ErrorKind::Denied`: a 401 or a 403 of an object store) from an I/O
failure. Approved by the owner on 2026-12-31 (part 44):

1. **`ErrorCode::Denied`, number 17, `PERSIA_DENIED`**: the object store refused the database's credentials. `Io` would
   hide the one storage failure whose remedy the message can name, and `Unauthenticated` is the server's word for its
   own caller.
2. **The server answers `INTERNAL`** (SPEC §12.2): the credentials are the node's, not the caller's, so
   `PERMISSION_DENIED` or `UNAUTHENTICATED` would send the caller after a key that is not wrong.
3. A storage kind added later maps to `Io` until it has a row: `ErrorKind` is `#[non_exhaustive]`, and a test over its
   `ALL` fails until then.
4. Additive: `ErrorCode` is `#[non_exhaustive]`; one line of `crates/persia/public-api.txt`.
