//! Every public item has a doctest (ROADMAP 10.3.1; ADR-0063's amendment of 2026-11-28): the coverage check of
//! `cargo xtask public-api`, over the items the renderer lists in `crates/persia/public-api.txt`, read from the same
//! rustdoc JSON (an item's `docs` string, the defining crate's for a re-exported item).
//!
//! The policy, mechanical so this check can apply it:
//!
//! - A **doctest** is a fenced code block in the item's own docs that rustdoc collects as Rust and runs
//!   ([`crate::fences::doctest`]`(info).runs`: no info word, `rust`, or a rustdoc attribute word such as
//!   `should_panic`; not `ignore`, `no_run`, `compile_fail`, `text` or another language).
//! - A struct, enum, union, trait, type alias, free function, free constant, static, macro and a **method that is not a
//!   getter** carry one of their own ([`Kind::needs_own_block`]).
//! - A **getter** is a method whose only parameter is `&self` and whose return type is not a `Result` or a
//!   `JobFuture` (a `&self` call that may fail, or starts a job, does something: `Db::commit`, `AsyncDb::refresh`).
//!   It, a field, a variant, a variant's field, an associated constant or type, and a trait's items, are covered by
//!   the block of the item they belong to (the type, the trait; a variant's field by its variant or its enum): their
//!   doctest is the owner's.
//! - A module is a namespace: the items in it are checked, the module itself needs no block.
//! - `impl Trait for Type` lines name no item and need no block: the type's covers them.
//! - [`EXEMPT`] lists the items that cannot carry a runnable block, each with its reason; an entry that names no
//!   listed item, or one that is covered without it, is stale and fails the check, so the list cannot outlive its
//!   reason.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, bail};

use crate::fences::{doctest, fences};

/// The items that need no runnable block, by their `public-api.txt` path, each with its reason (also in ADR-0063).
/// Keep it minimal: prefer writing the doctest.
pub const EXEMPT: [(&str, &str); 0] = [];

/// What one `pub` line of the listing names, with its docs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The path of the line (`persia::Db::close`): the path a user writes.
    pub path: String,
    /// Which kind of item the line is.
    pub kind: Kind,
    /// The path of the item this one belongs to: a method's, field's, variant's or associated item's type, a trait
    /// item's trait, a variant field's variant. `None` for the items of a module.
    pub owner: Option<String>,
    /// Its docs as rustdoc's JSON has them (the `docs` string; empty when `null`).
    pub docs: String,
}

/// The kinds of item a `pub` line names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `pub mod`.
    Module,
    /// `pub struct`.
    Struct,
    /// `pub enum`.
    Enum,
    /// `pub union`.
    Union,
    /// `pub trait`.
    Trait,
    /// `pub type`.
    TypeAlias,
    /// A free `pub fn`.
    Function,
    /// A free `pub const`.
    Const,
    /// `pub static`.
    Static,
    /// `pub macro`.
    Macro,
    /// A method of an inherent impl: `getter` when its only parameter is `&self` and it returns no `Result` or
    /// `JobFuture`.
    Method {
        /// Whether the method is a getter under the policy.
        getter: bool,
    },
    /// An associated constant of an inherent impl.
    AssocConst,
    /// An associated type of an inherent impl.
    AssocType,
    /// An item of a trait: a method, constant or type.
    TraitItem,
    /// A struct's field.
    Field,
    /// An enum's variant.
    Variant,
    /// A field of a struct variant.
    VariantField,
}

impl Kind {
    /// Whether an item of this kind carries a doctest of its own, or (`false`) is covered by its owner's.
    pub fn needs_own_block(self) -> bool {
        match self {
            Self::Struct
            | Self::Enum
            | Self::Union
            | Self::Trait
            | Self::TypeAlias
            | Self::Function
            | Self::Const
            | Self::Static
            | Self::Macro
            | Self::Method { getter: false } => true,
            Self::Module
            | Self::Method { getter: true }
            | Self::AssocConst
            | Self::AssocType
            | Self::TraitItem
            | Self::Field
            | Self::Variant
            | Self::VariantField => false,
        }
    }

    /// The word the report uses for the kind.
    fn word(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Struct => "struct",
            Self::Enum => "enum",
            Self::Union => "union",
            Self::Trait => "trait",
            Self::TypeAlias => "type alias",
            Self::Function => "function",
            Self::Const => "constant",
            Self::Static => "static",
            Self::Macro => "macro",
            Self::Method { getter: true } => "getter",
            Self::Method { getter: false } => "method",
            Self::AssocConst => "associated constant",
            Self::AssocType => "associated type",
            Self::TraitItem => "trait item",
            Self::Field => "field",
            Self::Variant => "variant",
            Self::VariantField => "variant field",
        }
    }
}

/// Whether `docs` hold a fenced block rustdoc collects as Rust and runs.
pub fn has_doctest(docs: &str) -> bool {
    fences(docs).iter().any(|f| doctest(f.info).runs)
}

/// The items of `items` the policy requires to carry a runnable block, or to be covered by their owner's, and that
/// are neither, each as `path (kind)`, sorted by path (the order the listing has them in); `exempt` are the paths
/// passed without one.
///
/// # Errors
/// A stale exemption: an entry of `exempt` that names no item of `items`, or one that is covered without it.
pub fn missing(items: &[Item], exempt: &[(&str, &str)]) -> Result<Vec<String>> {
    // A path may be listed more than once (a field and a method of one name): an owner covers when any item at
    // its path has a block.
    let mut blocks: BTreeMap<&str, bool> = BTreeMap::new();
    let mut owners: BTreeMap<&str, &str> = BTreeMap::new();
    for item in items {
        let has = has_doctest(&item.docs);
        *blocks.entry(&item.path).or_insert(false) |= has;
        if let Some(owner) = &item.owner {
            owners.insert(&item.path, owner);
        }
    }
    let exempt_paths: BTreeSet<&str> = exempt.iter().map(|(path, _)| *path).collect();
    let mut needed_exemptions: BTreeSet<&str> = BTreeSet::new();
    let mut out = Vec::new();
    for item in items {
        let covered = match item.kind {
            Kind::Module => true,
            kind if kind.needs_own_block() => has_doctest(&item.docs),
            _ => has_doctest(&item.docs) || owner_covers(&owners, &blocks, &item.path),
        };
        if covered {
            continue;
        }
        if exempt_paths.contains(item.path.as_str()) {
            needed_exemptions.insert(&item.path);
            continue;
        }
        out.push((item.path.as_str(), item.kind.word()));
    }
    for (path, _) in exempt {
        if !needed_exemptions.contains(path) {
            let listed = items.iter().any(|i| i.path == *path);
            bail!(
                "EXEMPT (xtask/src/public_api/doctests.rs) names `{path}`, which {}: remove the entry",
                if listed {
                    "has a doctest, or is covered by its owner's"
                } else {
                    "is not in the public surface"
                }
            );
        }
    }
    out.sort_unstable();
    Ok(out
        .into_iter()
        .map(|(path, kind)| format!("{path} ({kind})"))
        .collect())
}

/// Whether an owner of `path` has a block: the owner, or an owner of it (a variant's field through its variant to the
/// enum). A type's owner is its module, which is not recorded, so a type without a block is not covered.
fn owner_covers<'a>(
    owners: &BTreeMap<&'a str, &'a str>,
    blocks: &BTreeMap<&'a str, bool>,
    mut path: &'a str,
) -> bool {
    while let Some(owner) = owners.get(path) {
        if blocks.get(owner).copied().unwrap_or(false) {
            return true;
        }
        path = owner;
    }
    false
}

/// The check over the listed `items` with [`EXEMPT`].
///
/// # Errors
/// An item without a doctest, listing each, or a stale exemption.
pub fn check(items: &[Item]) -> Result<()> {
    let missing = missing(items, &EXEMPT)?;
    if missing.is_empty() {
        return Ok(());
    }
    bail!(
        "{} public item(s) lack a doctest, a fenced Rust block rustdoc runs on the item or (for a field, a variant, \
         an associated item or a getter) on its type (ADR-0063, ROADMAP 10.3.1):\n  {}",
        missing.len(),
        missing.join("\n  ")
    )
}

#[cfg(test)]
mod tests {
    use super::{Item, Kind, has_doctest, missing};

    fn item(path: &str, kind: Kind, owner: Option<&str>, docs: &str) -> Item {
        Item {
            path: path.to_owned(),
            kind,
            owner: owner.map(str::to_owned),
            docs: docs.to_owned(),
        }
    }

    const RUNS: &str = "Docs.\n\n```\nlet a = 1;\nassert_eq!(a, 1);\n```\n";
    const IGNORED: &str = "Docs.\n\n```ignore\nlet a = 1;\n```\n";
    const NO_RUN: &str = "Docs.\n\n```no_run\nlet a = 1;\n```\n";
    const TEXT: &str = "Docs.\n\n```text\nnot code\n```\n";

    #[test]
    fn a_block_counts_only_when_rustdoc_runs_it() {
        assert!(has_doctest(RUNS));
        assert!(has_doctest("```rust\nlet a = 1;\n```\n"));
        assert!(has_doctest("```should_panic\npanic!();\n```\n"));
        assert!(has_doctest("```edition2021\nlet a = 1;\n```\n"));
        assert!(!has_doctest(""));
        assert!(!has_doctest("Prose with `inline code` only."));
        assert!(!has_doctest(IGNORED));
        assert!(!has_doctest(NO_RUN));
        assert!(!has_doctest(TEXT));
        assert!(!has_doctest("```compile_fail\nlet a: u8 = \"\";\n```\n"));
        assert!(!has_doctest("```json\n{}\n```\n"));
        // A second block that runs covers the item even after one that does not.
        assert!(has_doctest(&format!("{TEXT}\n{RUNS}")));
    }

    #[test]
    fn an_item_without_a_block_fails_and_names_itself() {
        let items = [
            item("fix::Foo", Kind::Struct, None, "Only prose."),
            item("fix::Bar", Kind::Struct, None, RUNS),
            item("fix::run", Kind::Function, None, ""),
        ];
        assert_eq!(
            missing(&items, &[]).unwrap(),
            ["fix::Foo (struct)", "fix::run (function)"]
        );
    }

    #[test]
    fn an_item_whose_only_block_is_ignored_or_not_run_fails() {
        let items = [
            item("fix::A", Kind::Enum, None, IGNORED),
            item("fix::B", Kind::TypeAlias, None, NO_RUN),
            item("fix::C", Kind::Trait, None, TEXT),
        ];
        assert_eq!(
            missing(&items, &[]).unwrap(),
            ["fix::A (enum)", "fix::B (type alias)", "fix::C (trait)"]
        );
    }

    #[test]
    fn an_exempt_item_passes_with_a_block_or_without() {
        let items = [item("fix::Poll", Kind::Struct, None, "No block possible.")];
        assert_eq!(
            missing(&items, &[("fix::Poll", "needs a runtime")]).unwrap(),
            Vec::<String>::new()
        );
    }

    /// A getter, a variant, a field, a variant's field and an associated constant are covered by the type's block.
    #[test]
    fn members_of_a_type_with_a_block_pass() {
        let items = [
            item("fix::Foo", Kind::Struct, None, RUNS),
            item("fix::Foo::x", Kind::Field, Some("fix::Foo"), "A field."),
            item(
                "fix::Foo::len",
                Kind::Method { getter: true },
                Some("fix::Foo"),
                "",
            ),
            item("fix::Foo::MAX", Kind::AssocConst, Some("fix::Foo"), ""),
            item("fix::Foo::Out", Kind::AssocType, Some("fix::Foo"), ""),
            item("fix::E", Kind::Enum, None, RUNS),
            item("fix::E::A", Kind::Variant, Some("fix::E"), ""),
            item(
                "fix::E::B",
                Kind::Variant,
                Some("fix::E"),
                "A struct variant.",
            ),
            item("fix::E::B::x", Kind::VariantField, Some("fix::E::B"), ""),
            item("fix::Tr", Kind::Trait, None, RUNS),
            item("fix::Tr::call", Kind::TraitItem, Some("fix::Tr"), ""),
            item("fix::m", Kind::Module, None, ""),
        ];
        assert_eq!(missing(&items, &[]).unwrap(), Vec::<String>::new());
    }

    /// Without the type's block, each member fails by its own path; a member with its own block passes.
    #[test]
    fn members_of_a_type_without_a_block_fail() {
        let items = [
            item("fix::Foo", Kind::Struct, None, "Prose."),
            item("fix::Foo::x", Kind::Field, Some("fix::Foo"), ""),
            item(
                "fix::Foo::len",
                Kind::Method { getter: true },
                Some("fix::Foo"),
                "",
            ),
            item(
                "fix::Foo::name",
                Kind::Method { getter: true },
                Some("fix::Foo"),
                RUNS,
            ),
            item("fix::E", Kind::Enum, None, ""),
            item("fix::E::B", Kind::Variant, Some("fix::E"), ""),
            item("fix::E::B::x", Kind::VariantField, Some("fix::E::B"), ""),
        ];
        assert_eq!(
            missing(&items, &[]).unwrap(),
            [
                "fix::E (enum)",
                "fix::E::B (variant)",
                "fix::E::B::x (variant field)",
                "fix::Foo (struct)",
                "fix::Foo::len (getter)",
                "fix::Foo::x (field)",
            ]
        );
    }

    /// A method that is not a getter needs its own block, whether or not its type has one; a getter is one whose
    /// only parameter is `&self`.
    #[test]
    fn a_method_that_is_not_a_getter_needs_its_own_block() {
        let items = [
            item("fix::Foo", Kind::Struct, None, RUNS),
            item(
                "fix::Foo::set",
                Kind::Method { getter: false },
                Some("fix::Foo"),
                "",
            ),
            item(
                "fix::Foo::new",
                Kind::Method { getter: false },
                Some("fix::Foo"),
                RUNS,
            ),
        ];
        assert_eq!(missing(&items, &[]).unwrap(), ["fix::Foo::set (method)"]);
    }

    #[test]
    fn a_stale_exemption_fails() {
        let items = [
            item("fix::Foo", Kind::Struct, None, RUNS),
            item("fix::Foo::x", Kind::Field, Some("fix::Foo"), ""),
        ];
        // Not in the surface.
        let err = missing(&items, &[("fix::Gone", "was removed")])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("`fix::Gone`") && err.contains("not in the public surface"),
            "{err}"
        );
        // Has a block now.
        let err = missing(&items, &[("fix::Foo", "once lacked one")])
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("`fix::Foo`") && err.contains("has a doctest"),
            "{err}"
        );
        // Covered by its owner's block.
        let err = missing(&items, &[("fix::Foo::x", "a field")])
            .unwrap_err()
            .to_string();
        assert!(err.contains("`fix::Foo::x`"), "{err}");
    }

    /// The committed list names only items of the surface that need it (checked on the real JSON by
    /// `cargo xtask public-api`); here, that every entry has a reason.
    #[test]
    fn every_exemption_states_its_reason() {
        for (path, reason) in super::EXEMPT {
            assert!(path.starts_with("persia::"), "{path}");
            assert!(!reason.trim().is_empty(), "{path} has no reason");
        }
    }
}
