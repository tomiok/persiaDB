//! `cargo xtask proto`: regenerates `persia-proto`'s Rust code from `persia.proto` (ROADMAP 13.0.3, ADR-0079).
//!
//! protox parses the file in Rust, so no contributor needs `protoc`; tonic-prost-build writes the messages and the
//! tonic client and server into `crates/persia-proto/src/gen/`, which is committed (ADR-0003: no `build.rs`).
//! `--check` regenerates into a scratch directory and fails on any difference; `committed_proto_is_current` runs the
//! same comparison in `cargo test --workspace`, so CI's test job fails when the committed code is stale. Both refuse
//! a protocol that breaks SPEC §12.2's rules this command can see (proto3, package `persia.v1`, no imports, no `map`
//! fields, every enum starting at `*_UNSPECIFIED = 0`) until buf's lint (ROADMAP 11.1.2) checks them.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, anyhow, bail};
use protox::prost_reflect::prost_types::{DescriptorProto, EnumDescriptorProto, FileDescriptorSet};

const COMMAND: &str = "cargo xtask proto";
/// The include root of the protocol, relative to the repository root.
const PROTO_ROOT: &str = "crates/persia-proto/proto";
/// The protocol's one file, relative to [`PROTO_ROOT`].
const PROTO_FILE: &str = "persia/v1/persia.proto";
/// Where the generated code is committed, relative to the repository root.
const GEN_DIR: &str = "crates/persia-proto/src/gen";
/// The one file the generator writes for package `persia.v1`.
const GEN_FILE: &str = "persia.v1.rs";
/// The protocol's package (SPEC §12.2).
const PACKAGE: &str = "persia.v1";

pub fn run(root: &Path, args: &[String]) -> Result<bool> {
    match args {
        [] => {
            let code = generate(root)?;
            let path = root.join(GEN_DIR).join(GEN_FILE);
            std::fs::create_dir_all(root.join(GEN_DIR))
                .with_context(|| format!("creating {GEN_DIR}"))?;
            std::fs::write(&path, code).with_context(|| format!("writing {}", path.display()))?;
            println!("wrote {GEN_DIR}/{GEN_FILE}");
            Ok(true)
        }
        [flag] if flag == "--check" => {
            let current = check(root)?;
            if current {
                println!("{GEN_DIR}/{GEN_FILE} is current");
            } else {
                eprintln!(
                    "{GEN_DIR}/{GEN_FILE} differs from what {PROTO_FILE} generates: run `{COMMAND}` and commit it"
                );
            }
            Ok(current)
        }
        _ => bail!("usage: {COMMAND} [--check]"),
    }
}

/// Whether the committed code is byte-equal to what the protocol generates now.
fn check(root: &Path) -> Result<bool> {
    let committed = std::fs::read(root.join(GEN_DIR).join(GEN_FILE))
        .with_context(|| format!("reading {GEN_DIR}/{GEN_FILE} (run `{COMMAND}`)"))?;
    Ok(committed == generate(root)?)
}

/// The code the protocol generates, written by tonic-prost-build into a scratch directory under `target/` (it writes
/// only to a directory) and read back; the directory is removed afterwards.
fn generate(root: &Path) -> Result<Vec<u8>> {
    let mut compiler = protox::Compiler::new([root.join(PROTO_ROOT)])
        .map_err(|e| anyhow!("{PROTO_ROOT}: {e:?}"))?;
    // Source info carries the comments, which prost turns into the generated code's docs.
    compiler.include_source_info(true);
    compiler
        .open_file(PROTO_FILE)
        .map_err(|e| anyhow!("{PROTO_ROOT}/{PROTO_FILE}: {e:?}"))?;
    let descriptors = compiler.file_descriptor_set();
    let broken = rule_violations(&descriptors);
    if !broken.is_empty() {
        bail!(
            "{PROTO_FILE} breaks SPEC §12.2's evolution rules:\n  {}",
            broken.join("\n  ")
        );
    }

    let scratch = Scratch::new(root)?;
    tonic_prost_build::configure()
        // The transport feature only adds a client `connect()`; persia-proto has no transport.
        .build_transport(false)
        // The crate's own codec: prost's, with a message's entries counted before it is decoded (ROADMAP 13.0.34).
        .codec_path("crate::codec::Codec")
        // No `cargo:rerun-if-changed` lines: this is not a build script.
        .emit_rerun_if_changed(false)
        .out_dir(&scratch.0)
        .compile_fds(descriptors)
        .context("generating the protocol's code")?;
    let path = scratch.0.join(GEN_FILE);
    std::fs::read(&path).with_context(|| format!("reading the generated {}", path.display()))
}

/// What in the protocol breaks the rules of SPEC §12.2 that a descriptor shows; empty when it keeps them.
fn rule_violations(descriptors: &FileDescriptorSet) -> Vec<String> {
    let mut broken = Vec::new();
    for file in &descriptors.file {
        let name = file.name();
        // Field presence, and so the generated `Option`s, follow proto3's rules (SPEC §12.2).
        if file.syntax() != "proto3" {
            broken.push(format!("{name}: syntax `{}`, not proto3", file.syntax()));
        }
        if file.package() != PACKAGE {
            broken.push(format!(
                "{name}: package `{}`, not `{PACKAGE}`",
                file.package()
            ));
        }
        for import in &file.dependency {
            broken.push(format!(
                "{name}: imports `{import}` (the protocol imports nothing)"
            ));
        }
        for message in &file.message_type {
            message_violations(message, message.name(), &mut broken);
        }
        for enumeration in &file.enum_type {
            enum_violations(enumeration, enumeration.name(), &mut broken);
        }
    }
    broken
}

fn message_violations(message: &DescriptorProto, path: &str, broken: &mut Vec<String>) {
    for nested in &message.nested_type {
        let nested_path = format!("{path}.{}", nested.name());
        // protoc and protox write a `map` field as a nested entry message marked `map_entry`.
        if nested
            .options
            .as_ref()
            .is_some_and(protox::prost_reflect::prost_types::MessageOptions::map_entry)
        {
            broken.push(format!(
                "{path}: a `map` field (repeated key and value entries instead)"
            ));
        } else {
            message_violations(nested, &nested_path, broken);
        }
    }
    for enumeration in &message.enum_type {
        enum_violations(
            enumeration,
            &format!("{path}.{}", enumeration.name()),
            broken,
        );
    }
}

fn enum_violations(enumeration: &EnumDescriptorProto, path: &str, broken: &mut Vec<String>) {
    match enumeration.value.first() {
        Some(first) if first.number() == 0 && first.name().ends_with("_UNSPECIFIED") => {}
        _ => broken.push(format!(
            "{path}: the first value is not `*_UNSPECIFIED = 0`"
        )),
    }
}

/// A directory of its own under `target/xtask-proto/`, removed on drop (tests may generate concurrently).
struct Scratch(PathBuf);

impl Scratch {
    fn new(root: &Path) -> Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = root
            .join("target/xtask-proto")
            .join(format!("{}-{n}", std::process::id()));
        // A directory left by a killed run whose pid and counter come back is stale: start empty.
        if dir.exists() {
            std::fs::remove_dir_all(&dir).with_context(|| format!("clearing {}", dir.display()))?;
        }
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        Ok(Self(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // Best effort: a directory a killed or failed run leaves under target/xtask-proto/ is harmless (gitignored, never
        // read again) and stays until `cargo clean`.
        drop(std::fs::remove_dir_all(&self.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
    }

    #[test]
    fn committed_proto_is_current() {
        assert!(
            check(root()).unwrap(),
            "run `{COMMAND}` and commit the result"
        );
    }

    #[test]
    fn generation_is_deterministic_and_documents_the_service() {
        let first = generate(root()).unwrap();
        assert_eq!(first, generate(root()).unwrap());
        let text = String::from_utf8(first).unwrap();
        // The proto's comments become docs, and the server and client modules are there.
        assert!(
            text.contains("pub mod persia_service_server"),
            "no server module"
        );
        assert!(
            text.contains("pub mod persia_service_client"),
            "no client module"
        );
        assert!(
            text.contains("The SHA-256 of the blob's bytes, as 64 lowercase hex digits."),
            "the proto's comments are not the generated docs"
        );
    }

    /// A copy of the repository's tree under a scratch directory, with `proto` as its protocol file.
    fn repo_with(scratch: &Scratch, proto: &str) -> PathBuf {
        let copy = scratch.0.join("repo");
        let dir = copy.join(PROTO_ROOT).join("persia/v1");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("persia.proto"), proto).unwrap();
        copy
    }

    #[test]
    fn the_committed_proto_keeps_the_rules() {
        let mut compiler = protox::Compiler::new([root().join(PROTO_ROOT)]).unwrap();
        compiler.open_file(PROTO_FILE).unwrap();
        assert_eq!(
            rule_violations(&compiler.file_descriptor_set()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_proto_that_breaks_a_rule_is_refused() {
        let cases = [
            ("package persia.v2;", "package `persia.v2`"),
            (
                "package persia.v1; import \"persia/v1/other.proto\";",
                "imports `persia/v1/other.proto`",
            ),
            (
                "package persia.v1; message M { map<string, string> m = 1; }",
                "M: a `map` field",
            ),
            (
                "package persia.v1; enum E { E_FIRST = 0; }",
                "E: the first value",
            ),
            (
                "package persia.v1; message M { message N { enum E { A = 0; } } }",
                "M.N.E: the first value",
            ),
        ];
        for (body, expected) in cases {
            let scratch = Scratch::new(root()).unwrap();
            let copy = repo_with(&scratch, &format!("syntax = \"proto3\";\n{body}\n"));
            std::fs::write(
                copy.join(PROTO_ROOT).join("persia/v1/other.proto"),
                "syntax = \"proto3\";\npackage persia.v1;\n",
            )
            .unwrap();
            let error = format!("{:#}", generate(&copy).unwrap_err());
            assert!(error.contains(expected), "{body}: {error}");
        }
        // A proto2 file is refused too.
        let scratch = Scratch::new(root()).unwrap();
        let proto2 = repo_with(&scratch, "syntax = \"proto2\";\npackage persia.v1;\n");
        let error = format!("{:#}", generate(&proto2).unwrap_err());
        assert!(error.contains("not proto3"), "{error}");
        // The same tree with the rules kept generates.
        let scratch = Scratch::new(root()).unwrap();
        let fine = "syntax = \"proto3\";\npackage persia.v1;\nenum E { E_UNSPECIFIED = 0; }\nmessage M { repeated string m = 1; }\n";
        generate(&repo_with(&scratch, fine)).unwrap();
    }

    #[test]
    fn a_stale_committed_file_fails_the_check() {
        // A copy of the repository's proto tree with a changed generated file: `check` reports the difference.
        let scratch = Scratch::new(root()).unwrap();
        let copy = scratch.0.join("repo");
        let proto = copy.join(PROTO_ROOT).join("persia/v1");
        std::fs::create_dir_all(&proto).unwrap();
        std::fs::copy(
            root().join(PROTO_ROOT).join(PROTO_FILE),
            proto.join("persia.proto"),
        )
        .unwrap();
        std::fs::create_dir_all(copy.join(GEN_DIR)).unwrap();
        std::fs::write(copy.join(GEN_DIR).join(GEN_FILE), b"// stale\n").unwrap();
        assert!(!check(&copy).unwrap());
        // Regenerated, it passes.
        assert!(run(&copy, &[]).unwrap());
        // Generated at another absolute root, the code is the committed bytes: no path reaches the output.
        assert_eq!(
            std::fs::read(copy.join(GEN_DIR).join(GEN_FILE)).unwrap(),
            std::fs::read(root().join(GEN_DIR).join(GEN_FILE)).unwrap()
        );
        assert!(check(&copy).unwrap());
    }
}
