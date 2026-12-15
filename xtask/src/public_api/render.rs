//! Renders the public surface of a crate from rustdoc's JSON (format [`FORMAT_VERSION`]) as sorted lines of text:
//! one line per item, field, variant, method, associated item and trait impl, each named by the path a user writes
//! (`persia::TextOptions::boost`). Items another crate defines and the root re-exports (`pub use persia_engine::...`)
//! are expanded from that crate's JSON, as if defined at the re-export.
//!
//! A plain struct with a private field (or a `#[doc(hidden)]` one) ends with `{ /* private fields */ }`
//! (ROADMAP 10.5.33), as a tuple struct shows such a field as `_`: whether a caller can build the struct by its
//! fields, which decides whether an added field breaks them, is part of the surface. A unit struct and a plain struct
//! whose fields are all public have no mark.
//!
//! Left out on purpose, so the listing changes only when the surface does: blanket impls (`impl<T> From<T> for T`),
//! auto-trait impls other than `Send`, `Sync`, `Unpin`, `UnwindSafe` and `RefUnwindSafe`, the unstable
//! `StructuralPartialEq` marker, doc comments, spans and attributes other than `#[non_exhaustive]`. Items hidden with
//! `#[doc(hidden)]` are not in rustdoc's JSON. A synthesized auto-trait impl whose bounds name a private type is
//! rendered with the bounds [`STATED_AUTO_TRAIT_BOUNDS`] states (ROADMAP 10.1.36).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, bail};
use serde_json::Value as J;

use super::doctests::{Item, Kind};

/// The rustdoc JSON format this renderer reads: the one of the dated nightly in `.github/nightly-toolchain`.
pub const FORMAT_VERSION: u64 = 61;

/// The auto traits whose impls are listed: the ones a user relies on (a handle moved to a thread, kept across a
/// panic). `Freeze` and `UnsafeUnpin` are unstable or compiler detail.
const AUTO_TRAITS: [&str; 5] = ["Send", "Sync", "Unpin", "UnwindSafe", "RefUnwindSafe"];

/// The bounds of synthesized auto-trait impls, stated in public terms where rustdoc's would name a private type
/// (ROADMAP 10.1.36, ADR-0064's 2026-11-27 amendment): `(type, trait, where-predicates)`. rustdoc writes a synthesized
/// impl's bounds as the types of the fields that carry the parameters (`where Arc<Slot<T>>: Send`), so a field of a
/// private type names it. An impl whose bounds name a type rustdoc's `paths` does not list is rendered with its entry
/// here, and is an error without one. The entries are not computed: each is what the compiler derives from the
/// fields, checked by the type's tests (for `JobFuture`, `crates/persia/tests/job_future_auto_traits.rs`), which fail
/// to compile or fail when the type is `Send` or `Sync` under other conditions. An entry for a type of the rendered
/// crate that no impl looks up fails the rendering too, so the table cannot outlive the impl it states.
const STATED_AUTO_TRAIT_BOUNDS: [(&str, &str, &str); 2] = [
    // `Arc<Slot<T>>` is `Send` and `Sync` when `Slot<T>` is both, which its `Mutex<State<T>>` is when `T: Send`.
    ("persia::JobFuture<T>", "Send", "T: core::marker::Send"),
    ("persia::JobFuture<T>", "Sync", "T: core::marker::Send"),
];

/// One crate's rustdoc JSON.
pub struct Crate {
    json: J,
}

impl Crate {
    /// Parses `text`, rustdoc's JSON of one crate.
    ///
    /// # Errors
    /// Text that is not JSON, or of another format version than [`FORMAT_VERSION`].
    pub fn parse(text: &str) -> Result<Self> {
        let json: J = serde_json::from_str(text).context("rustdoc JSON")?;
        let version = json.get("format_version").and_then(J::as_u64);
        if version != Some(FORMAT_VERSION) {
            bail!(
                "rustdoc JSON format {version:?}, this renderer reads {FORMAT_VERSION}: update it with the nightly \
                 in .github/nightly-toolchain"
            );
        }
        Ok(Self { json })
    }

    /// The crate's own name: the first segment of its root module's path.
    fn name(&self) -> Option<&str> {
        let root = self.json.get("root")?;
        self.item(root)?.get("name")?.as_str()
    }

    fn item(&self, id: &J) -> Option<&J> {
        self.json.get("index")?.get(id_key(id)?)
    }

    /// The canonical path of `id` (`persia_engine::schema::field::TextOptions`), from the crate's `paths`.
    fn canonical(&self, id: &J) -> Option<String> {
        let summary = self.json.get("paths")?.get(id_key(id)?)?;
        let path: Vec<&str> = summary
            .get("path")?
            .as_array()?
            .iter()
            .filter_map(J::as_str)
            .collect();
        Some(path.join("::"))
    }

    /// The id of the item this crate defines at `canonical`.
    fn find(&self, canonical: &str) -> Option<J> {
        let paths = self.json.get("paths")?.as_object()?;
        paths.iter().find_map(|(key, summary)| {
            let own = summary.get("crate_id").and_then(J::as_u64) == Some(0);
            let path: Vec<&str> = summary
                .get("path")?
                .as_array()?
                .iter()
                .filter_map(J::as_str)
                .collect();
            (own && path.join("::") == canonical).then(|| J::String(key.clone()))
        })
    }
}

/// Whether `json` (a type, or bounds) names an item `c`'s `paths` does not list: a private type, which rustdoc writes
/// by its bare name.
fn names_unlisted(c: &Crate, json: &J) -> bool {
    match json {
        J::Object(map) => {
            let unlisted = map
                .get("resolved_path")
                .and_then(|p| p.get("id"))
                .is_some_and(|id| c.canonical(id).is_none());
            unlisted || map.values().any(|v| names_unlisted(c, v))
        }
        J::Array(all) => all.iter().any(|v| names_unlisted(c, v)),
        _ => false,
    }
}

/// The where clause `table` ([`STATED_AUTO_TRAIT_BOUNDS`] when rendering) states for the synthesized impl of the auto
/// trait `trait_` for `for_` (` where T: core::marker::Send`).
///
/// # Errors
/// No entry: rustdoc's bounds name a private type, and the renderer does not guess the public ones.
pub(super) fn stated_bounds(
    table: &[(&str, &str, &str)],
    for_: &str,
    trait_: &str,
) -> Result<String> {
    match table.iter().find(|(ty, t, _)| *ty == for_ && *t == trait_) {
        Some((_, _, "")) => Ok(String::new()),
        Some((_, _, predicates)) => Ok(format!(" where {predicates}")),
        None => bail!(
            "the synthesized `{trait_}` impl of `{for_}` names a private type in its bounds: state them in public \
             terms in STATED_AUTO_TRAIT_BOUNDS (xtask/src/public_api/render.rs), with a test of the type that checks \
             them, or make the type's fields name public types"
        ),
    }
}

/// Checks that every entry of `table` for a type of the crate `root` (`persia::JobFuture<T>` for `persia`) is in
/// `used`, the `(type, trait)` pairs a rendered impl looked up. Entries of other crates are not about this rendering.
///
/// # Errors
/// An entry no impl used: the type, its trait impl or its private bounds are gone, and the entry is stale.
pub(super) fn stated_bounds_all_used(
    table: &[(&str, &str, &str)],
    root: &str,
    used: &BTreeSet<(String, String)>,
) -> Result<()> {
    let prefix = format!("{root}::");
    for (ty, trait_, _) in table {
        if ty.starts_with(&prefix) && !used.contains(&((*ty).to_owned(), (*trait_).to_owned())) {
            bail!(
                "STATED_AUTO_TRAIT_BOUNDS (xtask/src/public_api/render.rs) states the `{trait_}` bounds of `{ty}`, \
                 but no synthesized impl with private bounds used them: remove the entry"
            );
        }
    }
    Ok(())
}

/// An id as the key of `index` and `paths`: ids are integers in the format, keys their decimal text.
fn id_key(id: &J) -> Option<String> {
    match id {
        J::Number(n) => Some(n.to_string()),
        J::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// The crates of a rendering: the root and those it re-exports from, by name (`persia_engine`).
pub struct Crates {
    root: String,
    by_name: BTreeMap<String, Crate>,
}

impl Crates {
    /// `root`'s surface, with `others` to expand its re-exports from.
    ///
    /// # Errors
    /// A crate without a name.
    pub fn new(root: Crate, others: Vec<Crate>) -> Result<Self> {
        let root_name = root
            .name()
            .context("the root crate has no name")?
            .to_owned();
        let mut by_name = BTreeMap::new();
        for c in others.into_iter().chain([root]) {
            let name = c.name().context("a crate has no name")?.to_owned();
            by_name.insert(name, c);
        }
        Ok(Self {
            root: root_name,
            by_name,
        })
    }
}

/// Where an item is: its crate, by name, and its id there.
#[derive(Clone)]
struct At<'a> {
    krate: &'a str,
    id: J,
}

/// A crate's public surface: its listing, and each listed item with its docs.
pub struct Surface {
    /// The lines of the listing, sorted, one per line with a final newline.
    pub text: String,
    /// Every item a `pub` line of [`Self::text`] names (not the `impl` lines), with its docs as rustdoc's JSON has
    /// them, for the doctest coverage check (`doctests.rs`, ROADMAP 10.3.1). In the order the items were reached.
    pub items: Vec<Item>,
}

/// The lines of `crates`' root surface, sorted, one per line with a final newline (the tests' view of a rendering).
///
/// # Errors
/// JSON whose shape this renderer does not know.
#[cfg(test)]
pub fn render(crates: &Crates) -> Result<String> {
    Ok(surface(crates)?.text)
}

/// `crates`' root surface: the lines [`render`] writes, and the items they name with their docs.
///
/// # Errors
/// JSON whose shape this renderer does not know.
pub fn surface(crates: &Crates) -> Result<Surface> {
    let mut r = Renderer {
        crates,
        names: BTreeMap::new(),
        lines: BTreeSet::new(),
        items: Vec::new(),
        stated_used: BTreeSet::new(),
    };
    let root = crates.by_name.get(&crates.root).context("no root crate")?;
    let root_id = root.json.get("root").context("no root id")?.clone();
    // Two passes: first the path a user writes for each reachable item, so a signature names `persia::Document`
    // and not `persia_engine::document::Document`; then the lines.
    let at = At {
        krate: &crates.root,
        id: root_id,
    };
    r.module(&at, &crates.root, Pass::Names)?;
    r.module(&at, &crates.root, Pass::Lines)?;
    stated_bounds_all_used(&STATED_AUTO_TRAIT_BOUNDS, &crates.root, &r.stated_used)?;
    let mut out = String::new();
    for line in &r.lines {
        out.push_str(line);
        out.push('\n');
    }
    items_match_lines(&out, r.items.len())?;
    Ok(Surface {
        text: out,
        items: r.items,
    })
}

/// The lines of a listing `text` that name an item: every line but an `impl` line and a `pub use` line (a re-export of
/// a crate outside the rendering, named and not expanded). Those are the items the doctest check reads.
fn item_lines(text: &str) -> usize {
    text.lines()
        .filter(|line| {
            !(line.starts_with("impl")
                || line.starts_with("unsafe impl")
                || line.starts_with("pub use "))
        })
        .count()
}

/// Checks that the `items` recorded for the doctest check (ROADMAP 10.3.1) are as many as the lines of `text` that name
/// one ([`item_lines`]): an item every `pub` line names is in the check, so an arm of the renderer that lists a kind
/// of item without recording it cannot pass the check vacuously.
///
/// # Errors
/// The two counts differ.
pub(super) fn items_match_lines(text: &str, items: usize) -> Result<()> {
    let lines = item_lines(text);
    if lines != items {
        bail!(
            "the listing has {lines} lines that name an item but {items} items were recorded for the doctest check: a \
             renderer arm lists an item without recording it (xtask/src/public_api/render.rs)"
        );
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Names,
    Lines,
}

struct Renderer<'a> {
    crates: &'a Crates,
    /// Canonical path → the path a user writes.
    names: BTreeMap<String, String>,
    lines: BTreeSet<String>,
    /// The items the lines name, with their docs ([`Surface::items`]).
    items: Vec<Item>,
    /// The `(type, trait)` of each [`STATED_AUTO_TRAIT_BOUNDS`] entry a rendered impl used.
    stated_used: BTreeSet<(String, String)>,
}

/// The docs of a rustdoc JSON item: its `docs` string, empty when `null`.
fn docs(item: &J) -> String {
    item.get("docs")
        .and_then(J::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Whether a function's signature is a getter's under the doctest policy (ADR-0063, ROADMAP 10.3.1): exactly one
/// parameter, `&self` (a shared borrow of `Self`, with or without a lifetime), and a return type that is not a
/// `Result` or a `JobFuture` ([`returns_result_or_future`]). `self`, `&mut self`, every method with another parameter,
/// and a `&self` method that may fail or returns a future (`Db::commit`, `AsyncDb::refresh`) are not getters.
fn is_getter(f: &J) -> bool {
    let inputs = f.pointer("/sig/inputs").and_then(J::as_array);
    let shared_self = match inputs.map(Vec::as_slice) {
        Some([input]) => {
            input.get(0).and_then(J::as_str) == Some("self")
                && input
                    .get(1)
                    .and_then(|t| t.get("borrowed_ref"))
                    .is_some_and(|r| {
                        r.get("is_mutable").and_then(J::as_bool) == Some(false)
                            && r.pointer("/type/generic").and_then(J::as_str) == Some("Self")
                    })
        }
        _ => false,
    };
    shared_self && !returns_result_or_future(f.pointer("/sig/output"))
}

/// Whether a function's return type `output` is a path whose last segment is `Result` (`persia::Result`,
/// `core::result::Result`, `io::Result`: a call that does something and may fail) or `JobFuture` (an async call), read
/// from rustdoc's `resolved_path` as the source wrote it; the outermost type only (`Option<Result<..>>` is not one).
fn returns_result_or_future(output: Option<&J>) -> bool {
    output
        .and_then(|o| o.pointer("/resolved_path/path"))
        .and_then(J::as_str)
        .and_then(|path| path.rsplit("::").next())
        .is_some_and(|last| last == "Result" || last == "JobFuture")
}

impl<'a> Renderer<'a> {
    /// Records `item`, listed at `path`, for the doctest check (in the lines pass only, as the lines are).
    fn record(&mut self, pass: Pass, item: &J, path: &str, kind: Kind, owner: Option<&str>) {
        if pass == Pass::Lines {
            self.items.push(Item {
                path: path.to_owned(),
                kind,
                owner: owner.map(str::to_owned),
                docs: docs(item),
            });
        }
    }

    fn krate(&self, name: &str) -> Result<&'a Crate> {
        self.crates
            .by_name
            .get(name)
            .with_context(|| format!("no rustdoc JSON for crate {name}"))
    }

    fn item(&self, at: &At<'_>) -> Result<&'a J> {
        self.krate(at.krate)?
            .item(&at.id)
            .with_context(|| format!("no item {} in {}", at.id, at.krate))
    }

    fn module(&mut self, at: &At<'a>, path: &str, pass: Pass) -> Result<()> {
        let item = self.item(at)?;
        let items = item
            .pointer("/inner/module/items")
            .and_then(J::as_array)
            .context("a module without items")?;
        for id in items {
            let child = At {
                krate: at.krate,
                id: id.clone(),
            };
            let child_item = self.item(&child)?;
            if !is_public(child_item) {
                continue;
            }
            let inner = child_item.get("inner").context("an item without inner")?;
            if let Some(u) = inner.get("use") {
                self.reexport(at.krate, u, path, pass)?;
            } else {
                let name = child_item
                    .get("name")
                    .and_then(J::as_str)
                    .context("an item without a name")?;
                self.item_at(&child, &format!("{path}::{name}"), pass)?;
            }
        }
        Ok(())
    }

    /// A `pub use`: the item it names, defined in this crate or another one, at `path::name`.
    fn reexport(&mut self, krate: &'a str, u: &J, path: &str, pass: Pass) -> Result<()> {
        let name = u
            .get("name")
            .and_then(J::as_str)
            .context("a use without a name")?;
        let source = u.get("source").and_then(J::as_str).unwrap_or(name);
        let Some(id) = u.get("id").filter(|id| !id.is_null()) else {
            self.line(pass, format!("pub use {path}::{name} = {source}"));
            return Ok(());
        };
        if u.get("is_glob").and_then(J::as_bool) == Some(true) {
            bail!("glob re-export {source}: not supported");
        }
        let c = self.krate(krate)?;
        if c.item(id).is_some() {
            let at = At {
                krate,
                id: id.clone(),
            };
            return self.item_at(&at, &format!("{path}::{name}"), pass);
        }
        let canonical = c
            .canonical(id)
            .with_context(|| format!("re-export {source} has no path"))?;
        let other = canonical.split("::").next().unwrap_or_default();
        let Some((other_name, other_crate)) = self.crates.by_name.get_key_value(other) else {
            // A crate outside the rendering (std): named, not expanded.
            self.line(pass, format!("pub use {path}::{name} = {canonical}"));
            return Ok(());
        };
        let at = At {
            krate: other_name.as_str(),
            id: other_crate
                .find(&canonical)
                .with_context(|| format!("{canonical} is not an item of {other}'s rustdoc JSON"))?,
        };
        self.item_at(&at, &format!("{path}::{name}"), pass)
    }

    fn line(&mut self, pass: Pass, line: String) {
        if pass == Pass::Lines {
            self.lines.insert(line);
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per item kind
    fn item_at(&mut self, at: &At<'a>, path: &str, pass: Pass) -> Result<()> {
        let item = self.item(at)?;
        if pass == Pass::Names
            && let Some(canonical) = self.krate(at.krate)?.canonical(&at.id)
        {
            self.names
                .entry(canonical)
                .or_insert_with(|| path.to_owned());
        }
        let inner = item.get("inner").context("an item without inner")?;
        let (kind, body) = inner
            .as_object()
            .and_then(|o| o.iter().next())
            .context("an empty inner")?;
        let attrs = attrs(item);
        match kind.as_str() {
            "module" => {
                self.line(pass, format!("pub mod {path}"));
                self.record(pass, item, path, Kind::Module, None);
                self.module(at, path, pass)?;
            }
            "struct" => {
                let generics = self.generics(at.krate, body.get("generics"))?;
                self.record(pass, item, path, Kind::Struct, None);
                let kind = body.get("kind").context("a struct without kind")?;
                if let Some(fields) = kind.get("tuple").and_then(J::as_array) {
                    let mut types = Vec::new();
                    for field in fields {
                        let f = match field {
                            J::Null => None,
                            id => Some(self.item(&At {
                                krate: at.krate,
                                id: id.clone(),
                            })?),
                        };
                        types.push(match f {
                            Some(f) if is_public(f) => {
                                self.ty(at.krate, f.pointer("/inner/struct_field"))?
                            }
                            _ => "_".to_owned(),
                        });
                    }
                    self.line(
                        pass,
                        format!("{attrs}pub struct {path}{generics}({})", types.join(", ")),
                    );
                } else if let Some(plain) = kind.get("plain") {
                    // ROADMAP 10.5.33: a struct with a private field cannot be built by a caller's struct literal, so
                    // a field added to it breaks nobody; one without can, so an added field breaks that literal. The
                    // JSON leaves private (and `#[doc(hidden)]`) fields out and says so; a listed field that is not
                    // public is private as well.
                    let fields = plain
                        .get("fields")
                        .and_then(J::as_array)
                        .context("a plain struct without fields")?;
                    let stripped = plain
                        .get("has_stripped_fields")
                        .and_then(J::as_bool)
                        .context("a plain struct without has_stripped_fields")?;
                    let mut private = stripped;
                    for id in fields {
                        let f = self.item(&At {
                            krate: at.krate,
                            id: id.clone(),
                        })?;
                        private |= !is_public(f);
                    }
                    let marker = if private {
                        " { /* private fields */ }"
                    } else {
                        ""
                    };
                    self.line(pass, format!("{attrs}pub struct {path}{generics}{marker}"));
                    self.fields(at.krate, fields, path, "field", pass)?;
                } else {
                    // A unit struct: a caller builds it by its name, so it counts as buildable.
                    self.line(pass, format!("{attrs}pub struct {path}{generics}"));
                }
                self.impls(at, body, path, pass)?;
            }
            "enum" => {
                let generics = self.generics(at.krate, body.get("generics"))?;
                self.line(pass, format!("{attrs}pub enum {path}{generics}"));
                self.record(pass, item, path, Kind::Enum, None);
                for variant in body
                    .get("variants")
                    .and_then(J::as_array)
                    .into_iter()
                    .flatten()
                {
                    self.variant(at.krate, variant, path, pass)?;
                }
                self.impls(at, body, path, pass)?;
            }
            "union" => {
                self.line(pass, format!("{attrs}pub union {path}"));
                self.record(pass, item, path, Kind::Union, None);
                self.impls(at, body, path, pass)?;
            }
            "function" => {
                let sig = self.function(at.krate, body, path)?;
                self.line(pass, sig);
                self.record(pass, item, path, Kind::Function, None);
            }
            "trait" => {
                self.line(pass, format!("{attrs}pub trait {path}"));
                self.record(pass, item, path, Kind::Trait, None);
                for id in body
                    .get("items")
                    .and_then(J::as_array)
                    .into_iter()
                    .flatten()
                {
                    let child = At {
                        krate: at.krate,
                        id: id.clone(),
                    };
                    let line = self.assoc(&child, path, true, pass)?;
                    self.line(pass, line);
                }
            }
            "constant" => {
                let ty = self.ty(at.krate, body.get("type"))?;
                self.line(pass, format!("pub const {path}: {ty}"));
                self.record(pass, item, path, Kind::Const, None);
            }
            "static" => {
                let ty = self.ty(at.krate, body.get("type"))?;
                self.line(pass, format!("pub static {path}: {ty}"));
                self.record(pass, item, path, Kind::Static, None);
            }
            "type_alias" => {
                let generics = self.generics(at.krate, body.get("generics"))?;
                let ty = self.ty(at.krate, body.get("type"))?;
                self.line(pass, format!("pub type {path}{generics} = {ty}"));
                self.record(pass, item, path, Kind::TypeAlias, None);
            }
            "macro" | "proc_macro" => {
                self.line(pass, format!("pub macro {path}"));
                self.record(pass, item, path, Kind::Macro, None);
            }
            other => bail!("item kind {other} at {path}: not supported"),
        }
        Ok(())
    }

    fn fields(
        &mut self,
        krate: &'a str,
        fields: &[J],
        path: &str,
        what: &str,
        pass: Pass,
    ) -> Result<()> {
        for id in fields {
            let f = self.item(&At {
                krate,
                id: id.clone(),
            })?;
            // A variant's fields have the enum's visibility; a struct's, their own.
            if what == "field" && !is_public(f) {
                continue;
            }
            let name = f
                .get("name")
                .and_then(J::as_str)
                .context("a field without a name")?;
            let ty = self.ty(krate, f.pointer("/inner/struct_field"))?;
            let kind = if what == "field" {
                Kind::Field
            } else {
                Kind::VariantField
            };
            self.record(pass, f, &format!("{path}::{name}"), kind, Some(path));
            self.line(pass, format!("pub {what} {path}::{name}: {ty}"));
        }
        Ok(())
    }

    fn variant(&mut self, krate: &'a str, id: &J, path: &str, pass: Pass) -> Result<()> {
        let v = self.item(&At {
            krate,
            id: id.clone(),
        })?;
        let name = v
            .get("name")
            .and_then(J::as_str)
            .context("a variant without a name")?;
        let attrs = attrs(v);
        let kind = v
            .pointer("/inner/variant/kind")
            .context("a variant without kind")?;
        let vpath = format!("{path}::{name}");
        self.record(pass, v, &vpath, Kind::Variant, Some(path));
        if let Some(fields) = kind.get("tuple").and_then(J::as_array) {
            let mut types = Vec::new();
            for field in fields {
                types.push(if field.is_null() {
                    "_".to_owned()
                } else {
                    let f = self.item(&At {
                        krate,
                        id: field.clone(),
                    })?;
                    self.ty(krate, f.pointer("/inner/struct_field"))?
                });
            }
            self.line(
                pass,
                format!("{attrs}pub variant {vpath}({})", types.join(", ")),
            );
        } else if let Some(fields) = kind.pointer("/struct/fields").and_then(J::as_array) {
            self.line(pass, format!("{attrs}pub variant {vpath} {{ .. }}"));
            self.fields(krate, fields, &vpath, "variant field", pass)?;
        } else {
            self.line(pass, format!("{attrs}pub variant {vpath}"));
        }
        Ok(())
    }

    fn impls(&mut self, at: &At<'a>, body: &J, path: &str, pass: Pass) -> Result<()> {
        if pass == Pass::Names {
            return Ok(());
        }
        for id in body
            .get("impls")
            .and_then(J::as_array)
            .into_iter()
            .flatten()
        {
            let imp = self.item(&At {
                krate: at.krate,
                id: id.clone(),
            })?;
            let i = imp
                .pointer("/inner/impl")
                .context("an impl without inner")?;
            if !i.get("blanket_impl").is_none_or(J::is_null) {
                continue;
            }
            let trait_ = i.get("trait").filter(|t| !t.is_null());
            match trait_ {
                None => {
                    for item in i.get("items").and_then(J::as_array).into_iter().flatten() {
                        let child = At {
                            krate: at.krate,
                            id: item.clone(),
                        };
                        if is_public(self.item(&child)?) {
                            let line = self.assoc(&child, path, false, pass)?;
                            self.line(pass, line);
                        }
                    }
                }
                Some(t) => {
                    let name = t.get("path").and_then(J::as_str).unwrap_or_default();
                    let last = name.rsplit("::").next().unwrap_or(name);
                    let synthetic = i.get("is_synthetic").and_then(J::as_bool) == Some(true);
                    if (synthetic && !AUTO_TRAITS.contains(&last)) || last == "StructuralPartialEq"
                    {
                        continue;
                    }
                    let negative = if i.get("is_negative").and_then(J::as_bool) == Some(true) {
                        "!"
                    } else {
                        ""
                    };
                    let unsafe_ = if i.get("is_unsafe").and_then(J::as_bool) == Some(true) {
                        "unsafe "
                    } else {
                        ""
                    };
                    let generics = self.generics(at.krate, i.get("generics"))?;
                    let trait_text = self.path(at.krate, t)?;
                    let for_ = self.ty(at.krate, i.get("for"))?;
                    let predicates = i.get("generics").and_then(|g| g.get("where_predicates"));
                    let krate = self.krate(at.krate)?;
                    let wheres =
                        if synthetic && predicates.is_some_and(|p| names_unlisted(krate, p)) {
                            let stated = stated_bounds(&STATED_AUTO_TRAIT_BOUNDS, &for_, last)?;
                            self.stated_used.insert((for_.clone(), last.to_owned()));
                            stated
                        } else {
                            self.where_clause(at.krate, i.get("generics"))?
                        };
                    self.line(
                        pass,
                        format!(
                            "{unsafe_}impl{generics} {negative}{trait_text} for {for_}{wheres}"
                        ),
                    );
                }
            }
        }
        Ok(())
    }

    /// An associated item of a type's inherent impl, or a trait's item, recorded for the doctest check with `path`
    /// (the type or the trait) as its owner.
    fn assoc(&mut self, at: &At<'a>, path: &str, in_trait: bool, pass: Pass) -> Result<String> {
        let item = self.item(at)?;
        let name = item
            .get("name")
            .and_then(J::as_str)
            .context("an associated item without a name")?;
        let inner = item.get("inner").context("an item without inner")?;
        let item_path = format!("{path}::{name}");
        if let Some(f) = inner.get("function") {
            let kind = if in_trait {
                Kind::TraitItem
            } else {
                Kind::Method {
                    getter: is_getter(f),
                }
            };
            self.record(pass, item, &item_path, kind, Some(path));
            return self.function(at.krate, f, &item_path);
        }
        if let Some(c) = inner.get("assoc_const") {
            let kind = if in_trait {
                Kind::TraitItem
            } else {
                Kind::AssocConst
            };
            self.record(pass, item, &item_path, kind, Some(path));
            let ty = self.ty(at.krate, c.get("type"))?;
            return Ok(format!("pub const {item_path}: {ty}"));
        }
        if let Some(t) = inner.get("assoc_type") {
            let kind = if in_trait {
                Kind::TraitItem
            } else {
                Kind::AssocType
            };
            self.record(pass, item, &item_path, kind, Some(path));
            let bounds = self.bounds(at.krate, t.get("bounds"))?;
            let value = match t.get("type").filter(|v| !v.is_null()) {
                Some(v) => format!(" = {}", self.ty(at.krate, Some(v))?),
                None => String::new(),
            };
            let colon = if bounds.is_empty() {
                String::new()
            } else {
                format!(": {bounds}")
            };
            let vis = if in_trait { "" } else { "pub " };
            return Ok(format!("{vis}type {item_path}{colon}{value}"));
        }
        bail!("associated item {item_path}: not supported")
    }

    fn function(&self, krate: &str, f: &J, path: &str) -> Result<String> {
        let header = f.get("header");
        let flag = |key: &str| header.and_then(|h| h.get(key)).and_then(J::as_bool) == Some(true);
        let mut quals = String::new();
        if flag("is_const") {
            quals.push_str("const ");
        }
        if flag("is_async") {
            quals.push_str("async ");
        }
        if flag("is_unsafe") {
            quals.push_str("unsafe ");
        }
        let generics = self.generics(krate, f.get("generics"))?;
        let sig = f.get("sig").context("a function without sig")?;
        let mut args = Vec::new();
        for input in sig
            .get("inputs")
            .and_then(J::as_array)
            .into_iter()
            .flatten()
        {
            let name = input.get(0).and_then(J::as_str).unwrap_or("_");
            let ty = input.get(1);
            args.push(if name == "self" {
                self_arg(ty).map_or_else(
                    || Ok::<_, anyhow::Error>(format!("self: {}", self.ty(krate, ty)?)),
                    Ok,
                )?
            } else {
                format!("{name}: {}", self.ty(krate, ty)?)
            });
        }
        let output = match sig.get("output").filter(|o| !o.is_null()) {
            Some(o) => format!(" -> {}", self.ty(krate, Some(o))?),
            None => String::new(),
        };
        let wheres = self.where_clause(krate, f.get("generics"))?;
        Ok(format!(
            "pub {quals}fn {path}{generics}({}){output}{wheres}",
            args.join(", ")
        ))
    }

    /// `<'a, T: Bound, const N: usize>`, without the synthetic params of `impl Trait` arguments.
    fn generics(&self, krate: &str, g: Option<&J>) -> Result<String> {
        let mut params = Vec::new();
        for p in g
            .and_then(|g| g.get("params"))
            .and_then(J::as_array)
            .into_iter()
            .flatten()
        {
            let name = p.get("name").and_then(J::as_str).unwrap_or("_");
            let kind = p.get("kind").context("a generic param without kind")?;
            if let Some(lt) = kind.get("lifetime") {
                let outlives: Vec<&str> = lt
                    .get("outlives")
                    .and_then(J::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(J::as_str)
                    .collect();
                params.push(if outlives.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}: {}", outlives.join(" + "))
                });
            } else if let Some(t) = kind.get("type") {
                if t.get("is_synthetic").and_then(J::as_bool) == Some(true) {
                    continue;
                }
                let bounds = self.bounds(krate, t.get("bounds"))?;
                params.push(if bounds.is_empty() {
                    name.to_owned()
                } else {
                    format!("{name}: {bounds}")
                });
            } else if let Some(c) = kind.get("const") {
                params.push(format!("const {name}: {}", self.ty(krate, c.get("type"))?));
            }
        }
        Ok(if params.is_empty() {
            String::new()
        } else {
            format!("<{}>", params.join(", "))
        })
    }

    fn where_clause(&self, krate: &str, g: Option<&J>) -> Result<String> {
        let mut preds = Vec::new();
        for p in g
            .and_then(|g| g.get("where_predicates"))
            .and_then(J::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(b) = p.get("bound_predicate") {
                let ty = self.ty(krate, b.get("type"))?;
                preds.push(format!("{ty}: {}", self.bounds(krate, b.get("bounds"))?));
            } else if let Some(l) = p.get("lifetime_predicate") {
                let lt = l.get("lifetime").and_then(J::as_str).unwrap_or("'_");
                let outlives: Vec<&str> = l
                    .get("outlives")
                    .and_then(J::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(J::as_str)
                    .collect();
                preds.push(format!("{lt}: {}", outlives.join(" + ")));
            } else if let Some(e) = p.get("eq_predicate") {
                preds.push(format!(
                    "{} = {}",
                    self.ty(krate, e.get("lhs"))?,
                    self.term(krate, e.get("rhs"))?
                ));
            }
        }
        Ok(if preds.is_empty() {
            String::new()
        } else {
            format!(" where {}", preds.join(", "))
        })
    }

    fn bounds(&self, krate: &str, bounds: Option<&J>) -> Result<String> {
        let mut out = Vec::new();
        for b in bounds.and_then(J::as_array).into_iter().flatten() {
            if let Some(t) = b.get("trait_bound") {
                let modifier = match t.get("modifier").and_then(J::as_str) {
                    Some("maybe") => "?",
                    Some("maybe_const") => "~const ",
                    _ => "",
                };
                out.push(format!(
                    "{modifier}{}",
                    self.path(krate, t.get("trait").context("a bound without trait")?)?
                ));
            } else if let Some(o) = b.get("outlives").and_then(J::as_str) {
                out.push(o.to_owned());
            } else if b.get("use").is_some() {
                out.push("use<..>".to_owned());
            }
        }
        Ok(out.join(" + "))
    }

    /// A path to a type or trait, with its generic args: the path a user writes when the rendering reaches the item,
    /// else its canonical path, else the path as rustdoc wrote it.
    fn path(&self, krate: &str, p: &J) -> Result<String> {
        let written = p.get("path").and_then(J::as_str).unwrap_or_default();
        let c = self.krate(krate)?;
        let canonical = p.get("id").and_then(|id| c.canonical(id));
        let name = match canonical {
            Some(canonical) => self.names.get(&canonical).cloned().unwrap_or(canonical),
            None => written.to_owned(),
        };
        let args = match p.get("args").filter(|a| !a.is_null()) {
            Some(a) => self.args(krate, a)?,
            None => String::new(),
        };
        Ok(format!("{name}{args}"))
    }

    fn args(&self, krate: &str, a: &J) -> Result<String> {
        if let Some(ab) = a.get("angle_bracketed") {
            let mut parts = Vec::new();
            for arg in ab.get("args").and_then(J::as_array).into_iter().flatten() {
                if let Some(t) = arg.get("type") {
                    parts.push(self.ty(krate, Some(t))?);
                } else if let Some(l) = arg.get("lifetime").and_then(J::as_str) {
                    parts.push(l.to_owned());
                } else if let Some(c) = arg.get("const") {
                    parts.push(c.get("expr").and_then(J::as_str).unwrap_or("_").to_owned());
                } else {
                    parts.push("_".to_owned());
                }
            }
            for c in ab
                .get("constraints")
                .and_then(J::as_array)
                .into_iter()
                .flatten()
            {
                let name = c.get("name").and_then(J::as_str).unwrap_or("_");
                if let Some(eq) = c.pointer("/binding/equality") {
                    parts.push(format!("{name} = {}", self.term(krate, Some(eq))?));
                } else if let Some(b) = c.pointer("/binding/constraint") {
                    parts.push(format!("{name}: {}", self.bounds(krate, Some(b))?));
                }
            }
            return Ok(if parts.is_empty() {
                String::new()
            } else {
                format!("<{}>", parts.join(", "))
            });
        }
        if let Some(p) = a.get("parenthesized") {
            let mut inputs = Vec::new();
            for i in p.get("inputs").and_then(J::as_array).into_iter().flatten() {
                inputs.push(self.ty(krate, Some(i))?);
            }
            let output = match p.get("output").filter(|o| !o.is_null()) {
                Some(o) => format!(" -> {}", self.ty(krate, Some(o))?),
                None => String::new(),
            };
            return Ok(format!("({}){output}", inputs.join(", ")));
        }
        Ok(String::new())
    }

    fn term(&self, krate: &str, t: Option<&J>) -> Result<String> {
        let t = t.context("a missing term")?;
        if let Some(ty) = t.get("type") {
            return self.ty(krate, Some(ty));
        }
        if let Some(c) = t.get("constant") {
            return Ok(c.get("expr").and_then(J::as_str).unwrap_or("_").to_owned());
        }
        self.ty(krate, Some(t))
    }

    fn ty(&self, krate: &str, t: Option<&J>) -> Result<String> {
        let t = t.context("a missing type")?;
        if let Some(p) = t.get("resolved_path") {
            return self.path(krate, p);
        }
        if let Some(g) = t.get("generic").and_then(J::as_str) {
            return Ok(g.to_owned());
        }
        if let Some(p) = t.get("primitive").and_then(J::as_str) {
            return Ok(p.to_owned());
        }
        if let Some(r) = t.get("borrowed_ref") {
            let lt = r
                .get("lifetime")
                .and_then(J::as_str)
                .map(|l| format!("{l} "))
                .unwrap_or_default();
            let m = if r.get("is_mutable").and_then(J::as_bool) == Some(true) {
                "mut "
            } else {
                ""
            };
            return Ok(format!("&{lt}{m}{}", self.ty(krate, r.get("type"))?));
        }
        if let Some(r) = t.get("raw_pointer") {
            let m = if r.get("is_mutable").and_then(J::as_bool) == Some(true) {
                "mut"
            } else {
                "const"
            };
            return Ok(format!("*{m} {}", self.ty(krate, r.get("type"))?));
        }
        if let Some(s) = t.get("slice") {
            return Ok(format!("[{}]", self.ty(krate, Some(s))?));
        }
        if let Some(a) = t.get("array") {
            let len = a.get("len").and_then(J::as_str).unwrap_or("_");
            return Ok(format!("[{}; {len}]", self.ty(krate, a.get("type"))?));
        }
        if let Some(items) = t.get("tuple").and_then(J::as_array) {
            let mut parts = Vec::new();
            for i in items {
                parts.push(self.ty(krate, Some(i))?);
            }
            return Ok(if parts.len() == 1 {
                format!("({},)", parts.join(""))
            } else {
                format!("({})", parts.join(", "))
            });
        }
        if let Some(b) = t.get("impl_trait") {
            return Ok(format!("impl {}", self.bounds(krate, Some(b))?));
        }
        if let Some(d) = t.get("dyn_trait") {
            let mut parts = Vec::new();
            for tr in d.get("traits").and_then(J::as_array).into_iter().flatten() {
                parts
                    .push(self.path(krate, tr.get("trait").context("a dyn trait without trait")?)?);
            }
            if let Some(l) = d.get("lifetime").and_then(J::as_str) {
                parts.push(l.to_owned());
            }
            return Ok(format!("dyn {}", parts.join(" + ")));
        }
        if let Some(q) = t.get("qualified_path") {
            let name = q.get("name").and_then(J::as_str).unwrap_or("_");
            let self_ty = self.ty(krate, q.get("self_type"))?;
            return Ok(match q.get("trait").filter(|t| !t.is_null()) {
                Some(tr) => format!("<{self_ty} as {}>::{name}", self.path(krate, tr)?),
                None => format!("{self_ty}::{name}"),
            });
        }
        if let Some(f) = t.get("function_pointer") {
            let sig = f.get("sig").context("a function pointer without sig")?;
            let mut inputs = Vec::new();
            for i in sig
                .get("inputs")
                .and_then(J::as_array)
                .into_iter()
                .flatten()
            {
                inputs.push(self.ty(krate, i.get(1))?);
            }
            let output = match sig.get("output").filter(|o| !o.is_null()) {
                Some(o) => format!(" -> {}", self.ty(krate, Some(o))?),
                None => String::new(),
            };
            return Ok(format!("fn({}){output}", inputs.join(", ")));
        }
        if t.get("infer").is_some() || t.as_str() == Some("infer") {
            return Ok("_".to_owned());
        }
        bail!("type {t}: not supported")
    }
}

/// `self`, `&self`, `&mut self` (or with a lifetime) for a receiver of type `Self`; `None` for another receiver type.
fn self_arg(ty: Option<&J>) -> Option<String> {
    let ty = ty?;
    if ty.get("generic").and_then(J::as_str) == Some("Self") {
        return Some("self".to_owned());
    }
    let r = ty.get("borrowed_ref")?;
    if r.pointer("/type/generic").and_then(J::as_str) != Some("Self") {
        return None;
    }
    let lt = r
        .get("lifetime")
        .and_then(J::as_str)
        .map(|l| format!("{l} "))
        .unwrap_or_default();
    let m = if r.get("is_mutable").and_then(J::as_bool) == Some(true) {
        "mut "
    } else {
        ""
    };
    Some(format!("&{lt}{m}self"))
}

fn is_public(item: &J) -> bool {
    item.get("visibility").and_then(J::as_str) == Some("public")
}

/// `#[non_exhaustive] `, the one attribute that is part of the surface, or nothing.
fn attrs(item: &J) -> &'static str {
    let non_exhaustive = item
        .get("attrs")
        .and_then(J::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("non_exhaustive")));
    if non_exhaustive {
        "#[non_exhaustive] "
    } else {
        ""
    }
}
