//! `cargo xtask public-api` over small fixture crates, and the committed snapshot's content (ROADMAP 10.1.12,
//! 10.1.16).
#![allow(clippy::needless_pass_by_value, clippy::too_many_lines)] // Fixtures: builders take the values they place.

use serde_json::{Value as J, json};

use super::render::{FORMAT_VERSION, render};
use super::{Crate, Crates, SNAPSHOT, diff};

/// A crate `fix` with a `#[non_exhaustive]` struct `Foo` (a public and a private field, an inherent impl with a
/// public and a private method, a `Clone` impl and a blanket impl), a private function, and a re-export of
/// `other::Bar`. `extra` is added to `Foo`'s inherent impl.
fn fix(extra: &[(u64, J)]) -> J {
    let mut index = json!({
        "0": {"id": 0, "name": "fix", "visibility": "public", "attrs": [],
              "inner": {"module": {"is_crate": true, "items": [1, 6, 7], "is_stripped": false}}},
        "1": {"id": 1, "name": "Foo", "visibility": "public", "attrs": ["non_exhaustive"],
              "inner": {"struct": {"kind": {"plain": {"fields": [2, 8, 15], "has_stripped_fields": true}},
                                   "generics": {"params": [], "where_predicates": []}, "impls": [3, 10, 11]}}},
        "2": {"id": 2, "name": "x", "visibility": "public", "attrs": [], "inner": {"struct_field": {"primitive": "u32"}}},
        "8": {"id": 8, "name": "hidden", "visibility": "default", "attrs": [],
              "inner": {"struct_field": {"primitive": "u8"}}},
        "15": {"id": 15, "name": "y", "visibility": "public", "attrs": [],
               "inner": {"struct_field": {"resolved_path": {"path": "Bar", "id": 9, "args": null}}}},
        "3": {"id": 3, "name": null, "visibility": "default", "attrs": [],
              "inner": {"impl": {"is_unsafe": false, "generics": {"params": [], "where_predicates": []},
                                 "trait": null, "for": {"resolved_path": {"path": "Foo", "id": 1, "args": null}},
                                 "items": [4, 5], "is_negative": false, "is_synthetic": false, "blanket_impl": null}}},
        "4": function("new", true, &json!([]), Some(&json!({"generic": "Self"}))),
        "5": function("private", false, &json!([]), None),
        "10": {"id": 10, "name": null, "visibility": "default", "attrs": [],
               "inner": {"impl": {"is_unsafe": false, "generics": {"params": [], "where_predicates": []},
                                  "trait": {"path": "Clone", "id": 20, "args": null},
                                  "for": {"resolved_path": {"path": "Foo", "id": 1, "args": null}},
                                  "items": [], "is_negative": false, "is_synthetic": false, "blanket_impl": null}}},
        "11": {"id": 11, "name": null, "visibility": "default", "attrs": [],
               "inner": {"impl": {"is_unsafe": false, "generics": {"params": [], "where_predicates": []},
                                  "trait": {"path": "From", "id": 21, "args": null},
                                  "for": {"generic": "T"}, "items": [], "is_negative": false, "is_synthetic": false,
                                  "blanket_impl": {"generic": "T"}}}},
        "6": function("helper", false, &json!([]), None),
        "7": {"id": 7, "name": null, "visibility": "public", "attrs": [],
              "inner": {"use": {"source": "other::Bar", "name": "Bar", "id": 9, "is_glob": false}}},
    });
    let impl_items = index
        .pointer_mut("/3/inner/impl/items")
        .and_then(J::as_array_mut)
        .unwrap();
    for (id, _) in extra {
        impl_items.push(json!(id));
    }
    let object = index.as_object_mut().unwrap();
    for (id, item) in extra {
        object.insert(id.to_string(), item.clone());
    }
    json!({
        "root": 0, "format_version": FORMAT_VERSION, "index": index,
        "paths": {
            "0": {"crate_id": 0, "path": ["fix"], "kind": "module"},
            "1": {"crate_id": 0, "path": ["fix", "inner", "Foo"], "kind": "struct"},
            "9": {"crate_id": 1, "path": ["other", "Bar"], "kind": "struct"},
            "20": {"crate_id": 2, "path": ["core", "clone", "Clone"], "kind": "trait"},
            "21": {"crate_id": 2, "path": ["core", "convert", "From"], "kind": "trait"},
        },
        "external_crates": {"1": {"name": "other"}, "2": {"name": "core"}},
    })
}

/// A method item `name(&self, extra_inputs...)`, public or not, returning `output`.
fn function(name: &str, public: bool, extra_inputs: &J, output: Option<&J>) -> J {
    let mut inputs = vec![
        json!(["self", {"borrowed_ref": {"lifetime": null, "is_mutable": false,
                                                            "type": {"generic": "Self"}}}]),
    ];
    inputs.extend(extra_inputs.as_array().cloned().unwrap_or_default());
    json!({"id": 0, "name": name, "visibility": if public { "public" } else { "default" }, "attrs": [],
           "inner": {"function": {"sig": {"inputs": inputs, "output": output, "is_c_variadic": false},
                                  "generics": {"params": [], "where_predicates": []},
                                  "header": {"is_const": false, "is_unsafe": false, "is_async": false, "abi": "Rust"},
                                  "has_body": true}}})
}

/// The crate `other`, whose struct `Bar(u64)` `fix` re-exports, with a method `get(&self) -> u64`.
fn other() -> J {
    json!({
        "root": 0, "format_version": FORMAT_VERSION,
        "index": {
            "0": {"id": 0, "name": "other", "visibility": "public", "attrs": [],
                  "inner": {"module": {"is_crate": true, "items": [9], "is_stripped": false}}},
            "9": {"id": 9, "name": "Bar", "visibility": "public", "attrs": [],
                  "inner": {"struct": {"kind": {"tuple": [12]}, "generics": {"params": [], "where_predicates": []},
                                       "impls": [13]}}},
            "12": {"id": 12, "name": "0", "visibility": "public", "attrs": [],
                   "inner": {"struct_field": {"primitive": "u64"}}},
            "13": {"id": 13, "name": null, "visibility": "default", "attrs": [],
                   "inner": {"impl": {"is_unsafe": false, "generics": {"params": [], "where_predicates": []},
                                      "trait": null, "for": {"resolved_path": {"path": "Bar", "id": 9, "args": null}},
                                      "items": [14], "is_negative": false, "is_synthetic": false,
                                      "blanket_impl": null}}},
            "14": function("get", true, &json!([]), Some(&json!({"primitive": "u64"}))),
        },
        // "15" sorts first: `find` must match the path, not take the first item of this crate.
        "paths": {"15": {"crate_id": 0, "path": ["other", "Unrelated"], "kind": "struct"},
                  "9": {"crate_id": 0, "path": ["other", "Bar"], "kind": "struct"}},
        "external_crates": {},
    })
}

fn rendered(fix: &J) -> String {
    let crates = Crates::new(
        Crate::parse(&fix.to_string()).unwrap(),
        vec![Crate::parse(&other().to_string()).unwrap()],
    )
    .unwrap();
    render(&crates).unwrap()
}

#[test]
fn a_fixture_crate_renders_its_public_items_sorted_with_its_re_exports_expanded() {
    assert_eq!(
        rendered(&fix(&[])),
        "#[non_exhaustive] pub struct fix::Foo { /* private fields */ }\n\
         impl core::clone::Clone for fix::Foo\n\
         pub field fix::Foo::x: u32\n\
         pub field fix::Foo::y: fix::Bar\n\
         pub fn fix::Bar::get(&self) -> u64\n\
         pub fn fix::Foo::new(&self) -> Self\n\
         pub struct fix::Bar(u64)\n"
    );
}

/// ROADMAP 10.1.12 [T]: a public item added without regenerating the snapshot fails the check, which names it; a
/// private one does not change the snapshot.
#[test]
fn a_public_item_added_without_regenerating_fails_the_check() {
    let committed = rendered(&fix(&[]));
    assert_eq!(diff(&committed, &committed), None);
    let private = fix(&[(30, function("internal", false, &json!([]), None))]);
    assert_eq!(diff(&committed, &rendered(&private)), None);
    let added = fix(&[(
        30,
        function(
            "len",
            true,
            &json!([["at", {"primitive": "usize"}]]),
            Some(&json!({"primitive": "usize"})),
        ),
    )]);
    let report = diff(&committed, &rendered(&added)).expect("the check fails");
    assert_eq!(
        report,
        "+ pub fn fix::Foo::len(&self, at: usize) -> usize\n"
    );
    // And the other way: an item removed is reported as such.
    let report = diff(&rendered(&added), &committed).expect("the check fails");
    assert_eq!(
        report,
        "- pub fn fix::Foo::len(&self, at: usize) -> usize\n"
    );
}

#[test]
fn a_snapshot_with_the_same_lines_in_another_order_fails_the_check() {
    let committed = rendered(&fix(&[]));
    let mut lines: Vec<&str> = committed.lines().collect();
    lines.reverse();
    let shuffled = format!("{}\n", lines.join("\n"));
    assert!(diff(&shuffled, &committed).is_some_and(|r| r.contains("another order")));
}

#[test]
fn json_of_another_format_version_is_refused() {
    let mut json = fix(&[]);
    json["format_version"] = json!(FORMAT_VERSION + 1);
    let err = Crate::parse(&json.to_string()).err().expect("refused");
    assert!(err.to_string().contains("format"), "{err}");
}

/// The committed snapshot (ROADMAP 10.1.16 [T]): the engine detail trimmed from `persia`'s surface is not in it, what
/// was kept on purpose is, and it covers the feature `async` but not the hidden `internal` layer or the test hooks.
#[test]
fn the_committed_snapshot_lists_only_what_is_kept_on_purpose() {
    let root = crate::repo_root().unwrap();
    let snapshot = std::fs::read_to_string(root.join(SNAPSHOT)).unwrap();
    for hidden in [
        "persia::CollectionSchema::hash(",
        "persia::CollectionSchema::hash_at(",
        "persia::CollectionSchema::canonical_index_definition(",
        "persia::CollectionSchema::from_json_in(",
        "persia::AnalyzerRef::parse_in(",
        "persia::Document::encode(",
        "persia::Document::decode(",
        "persia::Document::encoded_id(",
        "AnalyzerRegistry",
        "SchemaHash",
        "persia::internal",
        "maintain_now",
        "is_pack_mapped",
        "DetachedSlot",
        "ChunkSize",
        "persia_blob::",
        // ROADMAP 10.1.29: the binary encoding of a blob reference, the format layer's constructor and its error, and
        // the filter methods that take the engine's query limits.
        "persia::BlobRef::new(",
        "persia::BlobRef::encode(",
        "persia::BlobRef::decode(",
        "persia::BlobRef::encoded_len(",
        "persia::BlobRef::VERSION",
        "persia::BlobRef::MAX_ENCODED_LEN",
        "persia::Filter::from_json(",
        "persia::Filter::validate(",
        "persia_format::",
        "QueryLimits",
        // ROADMAP 10.1.30: a hit's sort values are the facade's type, not the engine's.
        "TypedSortValue",
        "persia_engine::search::SortValue",
        // ROADMAP 10.1.36: the private slot type `JobFuture`'s auto-trait bounds named.
        "Slot<",
    ] {
        assert!(!snapshot.contains(hidden), "{hidden} is in {SNAPSHOT}");
    }
    for kept in [
        "pub fn persia::Document::extra(",
        "pub fn persia::Document::insert_extra(",
        // ROADMAP 10.1.29: the facade's way to build a reference, and the value rules it checks.
        "pub fn persia::blob_ref(",
        "pub const persia::BlobRef::MAX_CHUNK_SIZE: u32",
        "pub fn persia::BlobRef::chunk_count(&self) -> u32",
        // ROADMAP 10.1.30: a hit's typed sort values, step and rank score.
        "#[non_exhaustive] pub enum persia::SortValue",
        "pub fn persia::Hit::sort_values(&self) -> &[persia::SortValue]",
        "pub fn persia::Hit::step(&self) -> core::option::Option<usize>",
        "pub fn persia::Hit::rank_score(&self) -> core::option::Option<f64>",
        "#[non_exhaustive] pub struct persia::TextOptions",
        "#[non_exhaustive] pub enum persia::FieldType",
        "pub struct persia::AsyncDb",
        "pub fn persia::SearchResponse::to_json(&self) -> persia::Result<alloc::string::String>",
        "impl serde_core::ser::Serialize for persia::SearchResponse",
        // ROADMAP 10.1.36: `JobFuture`'s auto traits in public terms.
        "impl<T> core::marker::Send for persia::JobFuture<T> where T: core::marker::Send\n",
        "impl<T> core::marker::Sync for persia::JobFuture<T> where T: core::marker::Send\n",
        "impl<T> core::marker::Unpin for persia::JobFuture<T>\n",
    ] {
        assert!(snapshot.contains(kept), "{kept} is not in {SNAPSHOT}");
    }
}

/// A resolved path to `id` (canonical `fix::...` or `core::...` in [`rich`]'s `paths`) with angle-bracketed `args`.
fn path(name: &str, id: u64, args: &[J]) -> J {
    let args = if args.is_empty() {
        J::Null
    } else {
        json!({"angle_bracketed": {"args": args.iter().map(|a| json!({"type": a})).collect::<Vec<_>>(),
                                   "constraints": []}})
    };
    json!({"path": name, "id": id, "args": args})
}

fn bound(trait_: J, modifier: &str) -> J {
    json!({"trait_bound": {"trait": trait_, "generic_params": [], "modifier": modifier}})
}

fn impl_item(
    id: u64,
    trait_: J,
    synthetic: bool,
    negative: bool,
    unsafe_: bool,
    generics: J,
) -> (String, J) {
    (
        id.to_string(),
        json!({"id": id, "name": null, "visibility": "default", "attrs": [],
               "inner": {"impl": {"is_unsafe": unsafe_, "generics": generics, "trait": trait_,
                                  "for": {"resolved_path": path("Gen", 1, &[json!({"generic": "T"})])},
                                  "items": [], "is_negative": negative, "is_synthetic": synthetic,
                                  "blanket_impl": null}}}),
    )
}

/// A crate whose items reach every type, bound, generic and impl form the renderer writes.
fn rich() -> J {
    let t = json!({"generic": "T"});
    let u8_ = json!({"primitive": "u8"});
    let no_generics = json!({"params": [], "where_predicates": []});
    let fn_u8 = json!({"path": "Fn", "id": 22, "args": {"parenthesized": {"inputs": [u8_], "output": u8_}}});
    let iter_item = json!({"path": "Iterator", "id": 23, "args": {"angle_bracketed": {"args": [],
        "constraints": [{"name": "Item", "args": null, "binding": {"equality": {"type": u8_}}}]}}});
    let sig_inputs = json!([
        ["self", {"borrowed_ref": {"lifetime": "'b", "is_mutable": true, "type": {"generic": "Self"}}}],
        ["a", {"borrowed_ref": {"lifetime": "'a", "is_mutable": false, "type": {"slice": t}}}],
        ["b", {"array": {"type": u8_, "len": "N"}}],
        ["c", {"tuple": [u8_]}],
        ["d", {"tuple": [u8_, {"primitive": "i8"}]}],
        ["e", {"raw_pointer": {"is_mutable": false, "type": u8_}}],
        ["f", {"raw_pointer": {"is_mutable": true, "type": u8_}}],
        ["g", {"impl_trait": [bound(fn_u8.clone(), "none")]}],
        ["h", {"resolved_path": path("Box", 24, &[json!({"dyn_trait": {"traits": [
            {"trait": {"path": "Send", "id": 25, "args": null}, "generic_params": []}], "lifetime": "'a"}})])}],
        ["i", {"qualified_path": {"name": "Item", "args": null, "self_type": t,
                                  "trait": {"path": "Iterator", "id": 23, "args": null}}}],
        ["j", {"function_pointer": {"sig": {"inputs": [["_", u8_]], "output": u8_, "is_c_variadic": false},
                                    "generic_params": [], "header": {}}}],
        ["k", {"resolved_path": path("Option", 26, &[json!("infer")])}],
        ["l", {"tuple": []}],
    ]);
    let generics = json!({"params": [
        {"name": "'b", "kind": {"lifetime": {"outlives": ["'a"]}}},
        {"name": "U", "kind": {"type": {"bounds": [bound(json!({"path": "Clone", "id": 20, "args": null}), "none"),
                                                   bound(json!({"path": "Sized", "id": 27, "args": null}), "maybe"),
                                                   bound(json!({"path": "Clone", "id": 20, "args": null}), "maybe_const")],
                                        "default": null, "is_synthetic": false}}},
        {"name": "impl Fn(u8) -> u8", "kind": {"type": {"bounds": [], "default": null, "is_synthetic": true}}},
        {"name": "N", "kind": {"const": {"type": {"primitive": "usize"}, "default": null}}},
    ], "where_predicates": [
        {"bound_predicate": {"type": t, "bounds": [bound(iter_item, "none")], "generic_params": []}},
        {"lifetime_predicate": {"lifetime": "'a", "outlives": ["'static"]}},
    ]});
    let method = json!({"id": 4, "name": "m", "visibility": "public", "attrs": [],
        "inner": {"function": {"sig": {"inputs": sig_inputs, "output": {"resolved_path": path("Result", 28, &[t.clone(), u8_.clone()])},
                                       "is_c_variadic": false},
                               "generics": generics,
                               "header": {"is_const": true, "is_unsafe": true, "is_async": false, "abi": "Rust"},
                               "has_body": true}}});
    let send = json!({"path": "Send", "id": 25, "args": null});
    let mut index = json!({
        "0": {"id": 0, "name": "fix", "visibility": "public", "attrs": [],
              "inner": {"module": {"is_crate": true, "items": [1, 30, 40], "is_stripped": false}}},
        "1": {"id": 1, "name": "Gen", "visibility": "public", "attrs": [],
              "inner": {"struct": {"kind": {"tuple": [2, 6]},
                                   "generics": {"params": [{"name": "'a", "kind": {"lifetime": {"outlives": []}}},
                                                           {"name": "T", "kind": {"type": {"bounds": [], "default": null,
                                                                                           "is_synthetic": false}}}],
                                                "where_predicates": []},
                                   "impls": [3, 10, 11, 12, 13, 14]}}},
        "2": {"id": 2, "name": "0", "visibility": "public", "attrs": [], "inner": {"struct_field": t}},
        "6": {"id": 6, "name": "1", "visibility": "default", "attrs": [], "inner": {"struct_field": u8_}},
        "40": {"id": 40, "name": "E", "visibility": "public", "attrs": ["non_exhaustive"],
               "inner": {"enum": {"generics": no_generics, "variants": [41, 42, 43], "has_stripped_variants": false,
                                  "impls": []}}},
        "41": {"id": 41, "name": "A", "visibility": "default", "attrs": [],
               "inner": {"variant": {"kind": "plain", "discriminant": null}}},
        "42": {"id": 42, "name": "B", "visibility": "default", "attrs": [],
               "inner": {"variant": {"kind": {"tuple": [44]}, "discriminant": null}}},
        "43": {"id": 43, "name": "C", "visibility": "default", "attrs": ["non_exhaustive"],
               "inner": {"variant": {"kind": {"struct": {"fields": [45], "has_stripped_fields": false}},
                                     "discriminant": null}}},
        "44": {"id": 44, "name": "0", "visibility": "default", "attrs": [], "inner": {"struct_field": u8_}},
        "45": {"id": 45, "name": "x", "visibility": "default", "attrs": [], "inner": {"struct_field": u8_}},
        "3": {"id": 3, "name": null, "visibility": "default", "attrs": [],
              "inner": {"impl": {"is_unsafe": false, "generics": no_generics, "trait": null,
                                 "for": {"resolved_path": path("Gen", 1, std::slice::from_ref(&t))},
                                 "items": [4, 5], "is_negative": false, "is_synthetic": false, "blanket_impl": null}}},
        "4": method,
        "5": {"id": 5, "name": "MAX", "visibility": "public", "attrs": [],
              "inner": {"assoc_const": {"type": {"primitive": "usize"}, "value": "_"}}},
        "30": {"id": 30, "name": "Tr", "visibility": "public", "attrs": [],
               "inner": {"trait": {"items": [31], "generics": no_generics, "bounds": []}}},
        "31": {"id": 31, "name": "A", "visibility": "default", "attrs": [],
               "inner": {"assoc_type": {"generics": no_generics, "bounds": [bound(json!({"path": "Clone", "id": 20, "args": null}), "none")],
                                        "type": null}}},
    });
    let object = index.as_object_mut().unwrap();
    let where_send = json!({"params": [{"name": "T", "kind": {"type": {"bounds": [], "default": null, "is_synthetic": false}}}],
        "where_predicates": [{"bound_predicate": {"type": {"generic": "T"}, "bounds": [bound(send.clone(), "none")],
                                                  "generic_params": []}}]});
    for (key, item) in [
        impl_item(10, send, true, false, true, where_send),
        impl_item(
            11,
            json!({"path": "Sync", "id": 29, "args": null}),
            true,
            true,
            false,
            no_generics.clone(),
        ),
        impl_item(
            12,
            json!({"path": "Freeze", "id": 32, "args": null}),
            true,
            false,
            false,
            no_generics.clone(),
        ),
        impl_item(
            13,
            json!({"path": "StructuralPartialEq", "id": 33, "args": null}),
            false,
            false,
            false,
            no_generics.clone(),
        ),
        impl_item(
            14,
            json!({"path": "Debug", "id": 34, "args": null}),
            false,
            false,
            false,
            no_generics,
        ),
    ] {
        object.insert(key, item);
    }
    let core = |path: &[&str]| json!({"crate_id": 2, "path": path, "kind": "trait"});
    json!({
        "root": 0, "format_version": FORMAT_VERSION, "index": index,
        "paths": {
            "1": {"crate_id": 0, "path": ["fix", "Gen"], "kind": "struct"}, "40": {"crate_id": 0, "path": ["fix", "E"], "kind": "enum"},
            "20": core(&["core", "clone", "Clone"]), "22": core(&["core", "ops", "Fn"]),
            "23": core(&["core", "iter", "Iterator"]), "24": core(&["alloc", "boxed", "Box"]),
            "25": core(&["core", "marker", "Send"]), "26": core(&["core", "option", "Option"]),
            "27": core(&["core", "marker", "Sized"]), "28": core(&["core", "result", "Result"]),
            "29": core(&["core", "marker", "Sync"]), "34": core(&["core", "fmt", "Debug"]),
        },
        "external_crates": {"2": {"name": "core"}},
    })
}

/// Every type, bound, generic and impl form, as written; `Freeze` and `StructuralPartialEq` impls left out.
#[test]
fn every_form_of_a_signature_renders_as_rust_writes_it() {
    let crates = Crates::new(
        Crate::parse(&rich().to_string()).unwrap(),
        vec![Crate::parse(&other().to_string()).unwrap()],
    )
    .unwrap();
    let text = render(&crates).unwrap();
    let mut expected = [
        "impl !core::marker::Sync for fix::Gen<T>",
        "#[non_exhaustive] pub enum fix::E",
        "#[non_exhaustive] pub variant fix::E::C { .. }",
        "impl core::fmt::Debug for fix::Gen<T>",
        "pub const fix::Gen::MAX: usize",
        "pub const unsafe fn fix::Gen::m<'b: 'a, U: core::clone::Clone + ?core::marker::Sized + ~const core::clone::Clone, const N: usize>\
         (&'b mut self, a: &'a [T], b: [u8; N], c: (u8,), d: (u8, i8), e: *const u8, f: *mut u8, \
         g: impl core::ops::Fn(u8) -> u8, h: alloc::boxed::Box<dyn core::marker::Send + 'a>, \
         i: <T as core::iter::Iterator>::Item, j: fn(u8) -> u8, k: core::option::Option<_>, l: ()) \
         -> core::result::Result<T, u8> where T: core::iter::Iterator<Item = u8>, 'a: 'static",
        "pub struct fix::Gen<'a, T>(T, _)",
        "pub variant field fix::E::C::x: u8",
        "pub variant fix::E::A",
        "pub variant fix::E::B(u8)",
        "pub trait fix::Tr",
        "type fix::Tr::A: core::clone::Clone",
        "unsafe impl<T> core::marker::Send for fix::Gen<T> where T: core::marker::Send",
    ];
    // The listing is sorted by line.
    expected.sort_unstable();
    assert_eq!(text, format!("{}\n", expected.join("\n")), "{text}");
}

/// ROADMAP 10.1.36: a synthesized auto-trait impl whose bounds name a type `paths` does not list (a private field
/// type, as rustdoc writes them) is not rendered with that name: without a stated entry, rendering fails and names the
/// impl and the table.
#[test]
fn an_auto_trait_impl_whose_bounds_name_a_private_type_needs_stated_bounds() {
    let mut fix = rich();
    let private = json!({"resolved_path": path("Slot", 99, &[json!({"generic": "T"})])});
    *fix.pointer_mut("/index/10/inner/impl/generics/where_predicates/0/bound_predicate/type")
        .unwrap() = private;
    let crates = Crates::new(
        Crate::parse(&fix.to_string()).unwrap(),
        vec![Crate::parse(&other().to_string()).unwrap()],
    )
    .unwrap();
    let err = render(&crates).unwrap_err().to_string();
    assert!(err.contains("`Send` impl of `fix::Gen<T>`"), "{err}");
    assert!(err.contains("STATED_AUTO_TRAIT_BOUNDS"), "{err}");
}

#[test]
fn stated_bounds_are_looked_up_by_type_and_trait() {
    use super::render::stated_bounds;
    let table = [
        ("fix::Gen<T>", "Send", "T: core::marker::Send"),
        ("fix::Gen<T>", "Sync", "T: core::marker::Send"),
    ];
    let send = stated_bounds(&table, "fix::Gen<T>", "Send").unwrap();
    assert_eq!(send, " where T: core::marker::Send");
    assert_eq!(stated_bounds(&table, "fix::Gen<T>", "Sync").unwrap(), send);
    assert!(stated_bounds(&table, "fix::Gen<T>", "Unpin").is_err());
    assert!(stated_bounds(&table, "fix::Other<T>", "Send").is_err());
}

/// A stated entry for a type of the rendered crate that no impl used is stale and fails the rendering; entries of
/// other crates are left alone.
#[test]
fn a_stated_bounds_entry_no_impl_uses_is_an_error() {
    use super::render::stated_bounds_all_used;
    use std::collections::BTreeSet;
    let table = [
        ("fix::Gen<T>", "Send", "T: core::marker::Send"),
        ("fix::Gen<T>", "Sync", "T: core::marker::Send"),
        ("other::Gen<T>", "Send", "T: core::marker::Send"),
    ];
    let pair = |ty: &str, t: &str| (ty.to_owned(), t.to_owned());
    let both: BTreeSet<_> = [pair("fix::Gen<T>", "Send"), pair("fix::Gen<T>", "Sync")].into();
    assert!(stated_bounds_all_used(&table, "fix", &both).is_ok());
    let send: BTreeSet<_> = [pair("fix::Gen<T>", "Send")].into();
    let err = stated_bounds_all_used(&table, "fix", &send)
        .unwrap_err()
        .to_string();
    assert!(err.contains("`Sync` bounds of `fix::Gen<T>`"), "{err}");
    // `fix_extra::` is another crate, not a path under `fix`.
    assert!(stated_bounds_all_used(&table, "fix_extra", &BTreeSet::new()).is_ok());
    assert!(stated_bounds_all_used(&table, "other", &BTreeSet::new()).is_err());
}

#[test]
fn the_command_takes_check_or_nothing() {
    assert!(!super::check_mode(&[]).unwrap());
    assert!(super::check_mode(&["--check".to_owned()]).unwrap());
    assert!(super::check_mode(&["--chek".to_owned()]).is_err());
    assert!(super::check_mode(&["--check".to_owned(), "x".to_owned()]).is_err());
}

/// The nightly the snapshot is built with is the dated one Miri and the fuzz targets use.
#[test]
fn the_snapshot_is_built_with_the_dated_nightly() {
    let root = crate::repo_root().unwrap();
    let nightly = super::nightly(&root).unwrap();
    let file = std::fs::read_to_string(root.join(".github/nightly-toolchain")).unwrap();
    assert_eq!(nightly, file.trim());
    assert!(nightly.starts_with("nightly-20"), "{nightly}");
}

/// ROADMAP 10.3.1: the renderer records each listed item with its docs, kind, owner and getter flag, from the
/// defining crate's JSON for a re-export, and the doctest check reads that list: here `Foo` carries a block, so its
/// field and its getter pass, while `Bar` (re-exported, no block) and a method with a parameter fail by their paths.
#[test]
fn the_surface_records_each_listed_item_with_its_docs_for_the_doctest_check() {
    use super::doctests::{Item, Kind, check, missing};
    let mut set = function(
        "set",
        true,
        &json!([["at", {"primitive": "usize"}]]),
        Some(&json!({"primitive": "usize"})),
    );
    set["docs"] = json!("Sets something.");
    let mut commit = function(
        "commit",
        true,
        &json!([]),
        Some(&json!({"resolved_path": {"path": "Result", "id": 28, "args": null}})),
    );
    commit["docs"] = json!("Commits: `&self` only, but it may fail.");
    let mut spawn = function(
        "spawn",
        true,
        &json!([]),
        Some(&json!({"resolved_path": {"path": "JobFuture", "id": 60, "args": null}})),
    );
    spawn["docs"] = json!("Starts a job: `&self` only, but returns a future.");
    let mut clear = function("clear", true, &json!([]), None);
    clear["docs"] = json!("Clears, `&mut self` only.\n\n```text\nnot code\n```\n");
    *clear
        .pointer_mut("/inner/function/sig/inputs/0/1/borrowed_ref/is_mutable")
        .unwrap() = json!(true);
    let mut fix = fix(&[(30, set), (31, clear), (32, commit), (33, spawn)]);
    fix["index"]["1"]["docs"] = json!("A struct.\n\n```\nassert_eq!(1, 1);\n```\n");
    fix["index"]["2"]["docs"] = json!("A field, documented in prose only.");
    let crates = Crates::new(
        Crate::parse(&fix.to_string()).unwrap(),
        vec![Crate::parse(&other().to_string()).unwrap()],
    )
    .unwrap();
    let surface = super::surface(&crates).unwrap();
    assert_eq!(surface.text, rendered(&fix));
    let item = |path: &str| -> &Item {
        surface
            .items
            .iter()
            .find(|i| i.path == path)
            .unwrap_or_else(|| panic!("{path} is not recorded"))
    };
    assert_eq!(
        (item("fix::Foo").kind, item("fix::Foo").owner.as_deref()),
        (Kind::Struct, None)
    );
    assert!(item("fix::Foo").docs.starts_with("A struct."));
    assert_eq!(
        (
            item("fix::Foo::x").kind,
            item("fix::Foo::x").owner.as_deref()
        ),
        (Kind::Field, Some("fix::Foo"))
    );
    // `new(&self) -> Self` is a getter by signature; `set(&self, at)`, `clear(&mut self)`, and the `&self`-only
    // `commit(&self) -> Result` and `spawn(&self) -> JobFuture` are not.
    assert_eq!(item("fix::Foo::new").kind, Kind::Method { getter: true });
    assert_eq!(
        item("fix::Foo::commit").kind,
        Kind::Method { getter: false }
    );
    assert_eq!(item("fix::Foo::spawn").kind, Kind::Method { getter: false });
    assert_eq!(item("fix::Foo::set").kind, Kind::Method { getter: false });
    assert_eq!(item("fix::Foo::clear").kind, Kind::Method { getter: false });
    // The re-export is recorded under the path a user writes, with the defining crate's docs (none here).
    assert_eq!(
        (item("fix::Bar").kind, item("fix::Bar").docs.as_str()),
        (Kind::Struct, "")
    );
    assert_eq!(
        (
            item("fix::Bar::get").kind,
            item("fix::Bar::get").owner.as_deref()
        ),
        (Kind::Method { getter: true }, Some("fix::Bar"))
    );
    // Private items and impl lines are not recorded.
    assert!(
        surface
            .items
            .iter()
            .all(|i| i.path != "fix::Foo::private" && i.path != "fix::helper")
    );
    assert_eq!(surface.items.len(), 10, "{:?}", surface.items);

    assert_eq!(
        missing(&surface.items, &[]).unwrap(),
        [
            "fix::Bar (struct)",
            "fix::Bar::get (getter)",
            "fix::Foo::clear (method)",
            "fix::Foo::commit (method)",
            "fix::Foo::set (method)",
            "fix::Foo::spawn (method)",
        ]
    );
    let err = check(&surface.items).unwrap_err().to_string();
    assert!(
        err.contains("6 public item(s) lack a doctest") && err.contains("fix::Bar (struct)"),
        "{err}"
    );
}

/// ROADMAP 10.3.1 (review): the items recorded for the doctest check are as many as the listing's lines that name
/// one, `impl` and `pub use` lines left out, so a renderer arm that lists without recording fails the rendering
/// rather than passing the check vacuously.
#[test]
fn the_recorded_items_are_as_many_as_the_listing_lines_that_name_one() {
    use super::render::items_match_lines;
    let mut fix = fix(&[]);
    // A re-export of a crate outside the rendering: a `pub use` line, which names no item of the surface.
    fix["index"]["50"] = json!({"id": 50, "name": null, "visibility": "public", "attrs": [],
        "inner": {"use": {"source": "std::vec::Vec", "name": "Vec", "id": null, "is_glob": false}}});
    fix["index"]["0"]["inner"]["module"]["items"] = json!([1, 6, 7, 50]);
    let crates = Crates::new(
        Crate::parse(&fix.to_string()).unwrap(),
        vec![Crate::parse(&other().to_string()).unwrap()],
    )
    .unwrap();
    let surface = super::surface(&crates).unwrap();
    assert!(surface.text.contains("pub use fix::Vec = std::vec::Vec\n"));
    assert!(
        surface
            .text
            .contains("impl core::clone::Clone for fix::Foo\n")
    );
    assert_eq!(surface.items.len(), 6, "{:?}", surface.items);
    assert!(items_match_lines(&surface.text, surface.items.len()).is_ok());
    let err = items_match_lines(&surface.text, surface.items.len() + 1)
        .unwrap_err()
        .to_string();
    assert!(err.contains("6 lines") && err.contains("7 items"), "{err}");
}

/// A plain struct item `name` with the fields `fields` (ids), whether rustdoc stripped some, and its attributes.
fn plain_struct(name: &str, fields: &[u64], stripped: bool, attrs: &J) -> J {
    json!({"name": name, "visibility": "public", "attrs": attrs,
           "inner": {"struct": {"kind": {"plain": {"fields": fields, "has_stripped_fields": stripped}},
                                "generics": {"params": [], "where_predicates": []}, "impls": []}}})
}

/// A field item `name: u8`, public or not.
fn field(name: &str, public: bool) -> J {
    json!({"name": name, "visibility": if public { "public" } else { "default" }, "attrs": [],
           "inner": {"struct_field": {"primitive": "u8"}}})
}

/// ROADMAP 10.5.33: a plain struct with a private field (one rustdoc stripped, or one it lists that is not public) is
/// marked `{ /* private fields */ }`, with or without `#[non_exhaustive]`; one whose fields are all public, a unit
/// struct and a tuple struct (which shows a private field as `_`) are not.
#[test]
fn a_struct_with_a_private_field_is_marked() {
    let mut index = json!({
        "0": {"id": 0, "name": "st", "visibility": "public", "attrs": [],
              "inner": {"module": {"is_crate": true, "items": [1, 2, 3, 4, 5, 6, 7, 8], "is_stripped": false}}},
        "1": plain_struct("Open", &[11, 12], false, &json!([])),
        "2": plain_struct("Stripped", &[21], true, &json!([])),
        "3": plain_struct("Listed", &[31, 32], false, &json!([])),
        "4": plain_struct("Closed", &[41], true, &json!(["non_exhaustive"])),
        "5": plain_struct("Wide", &[51], false, &json!(["non_exhaustive"])),
        "6": plain_struct("Empty", &[], false, &json!([])),
        "7": {"name": "Unit", "visibility": "public", "attrs": [],
              "inner": {"struct": {"kind": "unit", "generics": {"params": [], "where_predicates": []}, "impls": []}}},
        "8": {"name": "Pair", "visibility": "public", "attrs": [],
              "inner": {"struct": {"kind": {"tuple": [81, null]},
                                   "generics": {"params": [], "where_predicates": []}, "impls": []}}},
        "11": field("a", true),
        "12": field("b", true),
        "21": field("c", true),
        "31": field("d", true),
        "32": field("e", false),
        "41": field("f", true),
        "51": field("g", true),
        "81": field("0", true),
    });
    let mut paths = serde_json::Map::new();
    for (id, item) in index.as_object_mut().unwrap() {
        item["id"] = json!(id.parse::<u64>().unwrap());
        if let Some(name) = item["name"].as_str()
            && item["inner"].get("struct").is_some()
        {
            paths.insert(
                id.clone(),
                json!({"crate_id": 0, "path": ["st", name], "kind": "struct"}),
            );
        }
    }
    let krate = json!({"root": 0, "format_version": FORMAT_VERSION, "index": index, "paths": paths,
                       "external_crates": {}});
    let crates = Crates::new(Crate::parse(&krate.to_string()).unwrap(), vec![]).unwrap();
    assert_eq!(
        render(&crates).unwrap(),
        "#[non_exhaustive] pub struct st::Closed { /* private fields */ }\n\
         #[non_exhaustive] pub struct st::Wide\n\
         pub field st::Closed::f: u8\n\
         pub field st::Listed::d: u8\n\
         pub field st::Open::a: u8\n\
         pub field st::Open::b: u8\n\
         pub field st::Stripped::c: u8\n\
         pub field st::Wide::g: u8\n\
         pub struct st::Empty\n\
         pub struct st::Listed { /* private fields */ }\n\
         pub struct st::Open\n\
         pub struct st::Pair(u8, _)\n\
         pub struct st::Stripped { /* private fields */ }\n\
         pub struct st::Unit\n"
    );
}
