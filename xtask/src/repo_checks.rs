//! Repository invariants checked as tests (`cargo test -p xtask`): toolchain pinning (with the pin and the MSRV
//! that README and `benches/compare` repeat), fuzz target naming, `.gitignore`/`.gitattributes` behavior
//! (verified through git itself rather than by parsing the files), digest-pinned docker-compose images,
//! dependencies pinned to the version a module was audited against, the website guides (`repo_checks/guides.rs`,
//! `repo_checks/guide_api.rs`), the include paths of the published crates and the fuzz seed copies
//! (`repo_checks/includes.rs`), what their tests read at run time, their dev-dependencies and the golden fixture
//! copies (`repo_checks/packages.rs`), the shown samples equal to a doctest (`repo_checks/samples.rs`), the
//! samples' timeouts and relaxation budgets (`repo_checks/sample_clocks.rs`), the release policy pages
//! (`repo_checks/stability.rs`), versioning, the changelog and the published manifests (`repo_checks/release.rs`),
//! the release workflow, its script and every workflow's pinned actions (`repo_checks/dist.rs`), the lint of the
//! shell scripts and the workflows (`repo_checks/lint.rs`), the semver check of `persia`'s API
//! (`repo_checks/semver.rs`), the feature gates of `persia`'s tests (`repo_checks/gates.rs`), who may make a release
//! (`repo_checks/settings.rs`), the manual workflow that checks a Release's macOS downloads
//! (`repo_checks/macos_release.rs`), the script that writes the Homebrew tap's formulae (`repo_checks/tap.rs`), and
//! the nightly's slow tests running every test binary (`repo_checks/nightly.rs`).

#[cfg(test)]
mod binstall;
#[cfg(test)]
mod ci_macos;
#[cfg(test)]
mod dist;
#[cfg(test)]
mod gates;
#[cfg(test)]
mod guide_api;
#[cfg(test)]
mod guides;
#[cfg(test)]
mod includes;
#[cfg(test)]
mod install;
#[cfg(test)]
mod install_ps1;
#[cfg(test)]
mod lint;
#[cfg(test)]
mod macos_release;
#[cfg(test)]
mod nightly;
#[cfg(test)]
mod packages;
#[cfg(test)]
mod powershell;
#[cfg(test)]
mod release;
#[cfg(test)]
mod sample_clocks;
#[cfg(test)]
mod samples;
#[cfg(test)]
mod semver;
#[cfg(test)]
mod settings;
#[cfg(test)]
mod stability;
#[cfg(test)]
mod tap;

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::process::Command;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    fn read_toml(rel: &str) -> toml::Table {
        std::fs::read_to_string(root().join(rel))
            .unwrap()
            .parse()
            .unwrap()
    }

    fn get<'a>(table: &'a toml::Table, path: &[&str]) -> &'a toml::Value {
        let (first, rest) = path.split_first().unwrap();
        rest.iter().fold(&table[*first], |v, k| &v[*k])
    }

    fn git(args: &[&str]) -> std::process::Output {
        Command::new("git")
            .args(args)
            .current_dir(root())
            .output()
            .unwrap()
    }

    fn ignored(path: &str) -> bool {
        git(&["check-ignore", "--no-index", "-q", path])
            .status
            .success()
    }

    /// `git check-attr -z <name> -- <path>` prints `<path>\0<name>\0<value>\0`.
    fn attr(path: &str, name: &str) -> String {
        let out = git(&["check-attr", "-z", name, "--", path]);
        String::from_utf8(out.stdout)
            .unwrap()
            .split('\0')
            .nth(2)
            .unwrap()
            .to_owned()
    }

    // --- Toolchain (CLAUDE.md "Toolchain") ---

    #[test]
    fn channel_is_an_exact_release() {
        // "1.100" would float across patch releases and break reproducibility.
        let channel = get(&read_toml("rust-toolchain.toml"), &["toolchain", "channel"])
            .as_str()
            .unwrap()
            .to_owned();
        let parts: Vec<&str> = channel.split('.').collect();
        assert!(
            parts.len() == 3
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
            "{channel}"
        );
    }

    #[test]
    fn dod_gate_components_installed() {
        let components = get(
            &read_toml("rust-toolchain.toml"),
            &["toolchain", "components"],
        )
        .as_array()
        .unwrap()
        .clone();
        for needed in ["rustfmt", "clippy"] {
            assert!(
                components.iter().any(|c| c.as_str() == Some(needed)),
                "missing {needed}"
            );
        }
    }

    #[test]
    fn msrv_is_not_newer_than_the_pinned_toolchain() {
        // ADR-0075: the pin (development and CI) may be newer than the declared MSRV, never older, or CI would test
        // nothing the MSRV promises.
        let version = |v: &toml::Value| -> Vec<u64> {
            v.as_str()
                .unwrap()
                .split('.')
                .map(|p| p.parse().unwrap())
                .collect()
        };
        let channel = version(get(
            &read_toml("rust-toolchain.toml"),
            &["toolchain", "channel"],
        ));
        let msrv = version(get(
            &read_toml("Cargo.toml"),
            &["workspace", "package", "rust-version"],
        ));
        assert!(
            msrv <= channel,
            "rust-version {msrv:?} is newer than the pinned toolchain {channel:?} (ADR-0075)"
        );
    }

    /// The versions of the pinned toolchain that README states, in order: its badge's image (`badge/rust-X.Y.Z-`) and
    /// alt text (`alt="Rust X.Y.Z"`), and its sentence on the pinned toolchain (`` (Rust X.Y.Z) `` right after the
    /// link to `rust-toolchain.toml`). `None` for one that is missing or is not a version `X.Y.Z`, so a reworded
    /// README fails rather than passes unchecked.
    fn readme_pins(readme: &str) -> [Option<&str>; 3] {
        fn between<'a>(text: &'a str, start: &str, end: &str) -> Option<&'a str> {
            let (_, after) = text.split_once(start)?;
            let (version, _) = after.split_once(end)?;
            exact_version(version).then_some(version)
        }
        let badge = readme
            .lines()
            .find(|line| line.contains("img.shields.io/badge/rust-"));
        [
            badge.and_then(|line| between(line, "img.shields.io/badge/rust-", "-")),
            badge.and_then(|line| between(line, "alt=\"Rust ", "\"")),
            between(
                readme,
                "rustup installs the pinned toolchain from [`rust-toolchain.toml`](./rust-toolchain.toml) (Rust ",
                ")",
            ),
        ]
    }

    /// A version `X.Y.Z` of digits, as the pin is (`channel_is_an_exact_release`).
    fn exact_version(text: &str) -> bool {
        let parts: Vec<&str> = text.split('.').collect();
        parts.len() == 3
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
    }

    #[test]
    fn readme_states_the_pinned_toolchain() {
        // ROADMAP 10.5.55: README repeats the pin in its badge and its contributing sentence; a pin bump that misses
        // them fails here.
        let channel = get(&read_toml("rust-toolchain.toml"), &["toolchain", "channel"])
            .as_str()
            .unwrap()
            .to_owned();
        let readme = std::fs::read_to_string(root().join("README.md")).unwrap();
        // `readme_pins` reads the first badge and the first sentence: a second copy would go unchecked.
        for pattern in [
            "img.shields.io/badge/rust-",
            "rustup installs the pinned toolchain from",
        ] {
            let copies = readme.matches(pattern).count();
            assert_eq!(
                copies, 1,
                "README has {copies} copies of {pattern:?}, not one: check every copy here"
            );
        }
        let stated = readme_pins(&readme);
        let names = ["badge image", "badge alt text", "pinned-toolchain sentence"];
        for (name, version) in names.iter().zip(stated) {
            assert_eq!(
                version,
                Some(channel.as_str()),
                "README's {name} states another Rust than rust-toolchain.toml's channel {channel:?}: change them together"
            );
        }
    }

    #[test]
    fn the_readme_pins_are_read_from_their_places() {
        let readme = "<a href=\"./rust-toolchain.toml\"><img src=\"https://img.shields.io/badge/rust-1.100.1-000000?logo=rust\" alt=\"Rust 1.100.1\"></a>\n\
            rustup installs the pinned toolchain from [`rust-toolchain.toml`](./rust-toolchain.toml) (Rust 1.100.1). The MSRV";
        assert_eq!(readme_pins(readme), [Some("1.100.1"); 3]);
        let moved = readme.replacen("rust-1.100.1-", "rust-1.101.0-", 1);
        assert_eq!(
            readme_pins(&moved),
            [Some("1.101.0"), Some("1.100.1"), Some("1.100.1")]
        );
        let reworded = readme.replace("rustup installs", "Rustup installs");
        assert_eq!(readme_pins(&reworded)[2], None);
        let floating = readme.replace("alt=\"Rust 1.100.1\"", "alt=\"Rust 1.100\"");
        assert_eq!(readme_pins(&floating)[1], None);
        assert_eq!(readme_pins("no badge here"), [None; 3]);
    }

    #[test]
    fn the_compare_workspace_declares_the_root_msrv() {
        // ROADMAP 10.5.55: `benches/compare` is its own workspace (no `rust-version.workspace = true` reaches it), so
        // it repeats the root MSRV; a raise that misses it fails here.
        let root_msrv = get(
            &read_toml("Cargo.toml"),
            &["workspace", "package", "rust-version"],
        )
        .clone();
        let compare = get(
            &read_toml("benches/compare/Cargo.toml"),
            &["workspace", "package", "rust-version"],
        )
        .clone();
        assert_eq!(
            compare, root_msrv,
            "benches/compare/Cargo.toml's rust-version differs from the root Cargo.toml's (ADR-0075): change them together"
        );
        // And each of its members inherits it, as the root workspace's do (`every_member_inherits_msrv`).
        let members = root().join("benches/compare/crates");
        let mut count = 0;
        for entry in std::fs::read_dir(&members).unwrap() {
            let manifest = entry.unwrap().path().join("Cargo.toml");
            if !manifest.exists() {
                continue;
            }
            let table: toml::Table = std::fs::read_to_string(&manifest).unwrap().parse().unwrap();
            assert_eq!(
                table["package"]
                    .get("rust-version")
                    .and_then(|v| v.get("workspace")),
                Some(&toml::Value::Boolean(true)),
                "{}",
                manifest.display()
            );
            count += 1;
        }
        assert!(count > 1, "{count}");
    }

    #[test]
    fn nightly_is_dated() {
        // Nightly-only tools (Miri, cargo-fuzz) must be reproducible too.
        let nightly = std::fs::read_to_string(root().join(".github/nightly-toolchain")).unwrap();
        let date = nightly.trim().strip_prefix("nightly-").unwrap();
        let b = date.as_bytes();
        assert!(
            b.len() == 10
                && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 {
                    *c == b'-'
                } else {
                    c.is_ascii_digit()
                }),
            "{nightly}"
        );
    }

    #[test]
    fn every_member_inherits_msrv() {
        let members = get(&read_toml("Cargo.toml"), &["workspace", "members"])
            .as_array()
            .unwrap()
            .clone();
        let mut manifests = Vec::new();
        for pattern in members.iter().map(|m| m.as_str().unwrap()) {
            match pattern.strip_suffix("/*") {
                Some(dir) => {
                    for entry in std::fs::read_dir(root().join(dir)).unwrap() {
                        let manifest = entry.unwrap().path().join("Cargo.toml");
                        if manifest.exists() {
                            manifests.push(manifest);
                        }
                    }
                }
                None => manifests.push(root().join(pattern).join("Cargo.toml")),
            }
        }
        assert!(manifests.len() > 1);
        for manifest in manifests {
            let table: toml::Table = std::fs::read_to_string(&manifest).unwrap().parse().unwrap();
            assert_eq!(
                table["package"]
                    .get("rust-version")
                    .and_then(|v| v.get("workspace")),
                Some(&toml::Value::Boolean(true)),
                "{}",
                manifest.display()
            );
        }
    }

    // --- Fuzz targets (ROADMAP 1.11.1) ---

    #[test]
    fn fuzz_bins_are_named_after_their_files() {
        // .github/workflows/fuzz.yml builds its matrix from fuzz_targets/*.rs and runs `cargo fuzz run <stem>`.
        let mut bins: Vec<(String, String)> = get(&read_toml("fuzz/Cargo.toml"), &["bin"])
            .as_array()
            .unwrap()
            .iter()
            .map(|b| {
                let field = |k: &str| b[k].as_str().unwrap().to_owned();
                (field("name"), field("path"))
            })
            .collect();
        bins.sort();
        let mut files: Vec<(String, String)> = std::fs::read_dir(root().join("fuzz/fuzz_targets"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter_map(|f| {
                let stem = f.strip_suffix(".rs")?.to_owned();
                Some((stem, format!("fuzz_targets/{f}")))
            })
            .collect();
        files.sort();
        assert_ne!(files.len(), 0);
        assert_eq!(bins, files);
    }

    // --- .gitignore / .gitattributes (golden fixtures must stay byte-exact, SPEC §15) ---

    #[test]
    fn must_commit_paths_are_not_ignored() {
        for path in [
            "tests/fixtures/v1/basic.persia",
            "tests/fixtures/v1/basic.persia.blobs",
            "crates/persia-engine/tests/fixtures/seg.persia",
            "crates/persia-format/proptest-regressions/frame.txt",
            "crates/persia-format/src/snapshots/header.snap",
            "fuzz/corpus/frame_scanner/seed1",
            "fuzz/Cargo.lock",
            "Cargo.lock",
            "benches/compare/Cargo.lock",
            "benches/compare/datasets/checksums/200k.sha256",
            "benches/compare/DECISION.md",
            ".claude/settings.json",
        ] {
            assert!(!ignored(path), "{path} must be committable");
        }
    }

    #[test]
    fn build_and_scratch_outputs_are_ignored() {
        for path in [
            "target/debug/persia",
            "fuzz/target/x",
            "fuzz/artifacts/frame_scanner/crash-1",
            "fuzz/corpus-local/reader/abc",
            "benches/compare/target/release/compare",
            "benches/compare/data/msmarco/200k/corpus.jsonl",
            "benches/compare/results/2026-11-29-200k-abc.json",
            "app.persia",
            "app.persia.blobs",
            "crates/persia-format/src/snapshots/header.snap.new",
            ".claude/settings.local.json",
        ] {
            assert!(ignored(path), "{path} must be ignored");
        }
    }

    #[test]
    fn fixtures_are_binary() {
        // `binary` = -text -diff -merge: no EOL conversion can corrupt golden bytes.
        for path in [
            "tests/fixtures/v1/basic.persia",
            "tests/fixtures/v1/frame.txt",
            "crates/persia-format/tests/fixtures/v1/frame.dat",
            "sdk/go/testdata/a.golden",
            "fuzz/corpus/x/seed",
            "a.bin",
            "seed.zst",
        ] {
            assert_eq!(attr(path, "text"), "unset", "{path}");
            assert_eq!(attr(path, "diff"), "unset", "{path}");
        }
    }

    // --- Safety (CLAUDE.md "Safety & errors") ---

    /// Files that may `allow(unsafe_code)`, each justified by an ADR. Adding one means amending ADR-0010 (or writing
    /// a new ADR) first.
    const UNSAFE_ALLOWED: &[&str] = &[
        "crates/persia-format/src/mmap.rs",                 // ADR-0010
        "crates/persia-format/tests/mmap_rename.rs", // ADR-0010: maps its own temporary files
        "crates/persia-format/tests/source_props.rs", // ADR-0010: maps its own temporary files
        "crates/persia-storage/src/container/mapped.rs", // ADR-0017
        "crates/persia-storage/tests/container_mapped.rs", // ADR-0017: maps containers it owns (unsafe enable_mapped_reads)
        "crates/persia-storage/tests/container_process.rs", // ADR-0017: maps containers it owns
        "crates/persia-storage/benches/container_read.rs", // ADR-0017: maps a container it owns
        "crates/persia-blob/benches/pack.rs", // ADR-0049 item 12: maps a pack it owns (unsafe MapPermit::new)
        "crates/persia-storage/src/sys.rs",   // ADR-0021
        "crates/persia-engine/src/db/read_only/mapped.rs", // ADR-0017 amended: the read-only open's mapping
        "crates/persia-blob/src/pack/store/read_only_mapped.rs", // ADR-0017 amended: the read-only pack's mapping
        "crates/persia-analysis/tests/allocations.rs",           // ADR-0026: counting allocator
        "crates/persia-engine/tests/flush_memory.rs",            // ADR-0026: counting allocator
        "crates/persia-engine/benches/search.rs", // ADR-0026 amended (ROADMAP 15.2.9): counting allocator
        "crates/persia/benches/search.rs", // ADR-0026 amended (ROADMAP 15.2.9): counting allocator
    ];

    #[test]
    fn unsafe_code_is_relaxed_only_where_an_adr_allows_it() {
        // This file names the lint in its own checks.
        let out = git(&[
            "grep",
            "-n",
            "unsafe_code",
            "--",
            "*.rs",
            ":(exclude)xtask/src/repo_checks.rs",
        ]);
        // `git grep` exits 1 when nothing matches; anything else means the listing cannot be trusted.
        assert!(
            matches!(out.status.code(), Some(0 | 1)),
            "git grep failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let listing = String::from_utf8(out.stdout).unwrap();
        let offenders: Vec<&str> = listing
            .lines()
            .filter(|line| {
                let (file, rest) = line.split_once(':').unwrap();
                let text = rest.split_once(':').unwrap().1.trim();
                // A crate root may forbid the lint, or (ADR-0017) deny it so one module can allow it: neither
                // relaxes it by itself.
                !matches!(text, "#![forbid(unsafe_code)]" | "#![deny(unsafe_code)]")
                    && !UNSAFE_ALLOWED.contains(&file)
            })
            .collect();
        assert!(
            offenders.is_empty(),
            "unsafe_code relaxed outside UNSAFE_ALLOWED: {offenders:#?}"
        );
    }

    // --- Audited dependencies (ROADMAP 5.4.6) ---

    /// The `fst` version `crates/persia-engine/src/segment/read/fst_check.rs` was audited against. Change it only
    /// after the re-audit that module's "Bumping `fst`" section lists.
    const FST_AUDITED: &str = "0.4.7";

    /// Its crates.io checksum: a `[patch]` that keeps the version number but swaps the source fails the check.
    const FST_AUDITED_CHECKSUM: &str =
        "7ab85b9b05e3978cc9a9cf8fea7f01b494e1a09ed3037e16ba39edc7a29eb61a";

    /// `(version, source, checksum)` of every locked package called `name`.
    fn locked(lockfile: &str, name: &str) -> Vec<[String; 3]> {
        let field = |p: &toml::Value, key: &str| {
            p.get(key).and_then(|v| v.as_str()).unwrap_or("").to_owned()
        };
        get(&read_toml(lockfile), &["package"])
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str() == Some(name))
            .map(|p| {
                [
                    field(p, "version"),
                    field(p, "source"),
                    field(p, "checksum"),
                ]
            })
            .collect()
    }

    #[test]
    fn fst_is_the_audited_version() {
        let how = "re-audit segment/read/fst_check.rs (its \"Bumping `fst`\" section) before changing FST_AUDITED";
        let pin = format!("={FST_AUDITED}");
        for (manifest, path) in [
            ("Cargo.toml", &["workspace", "dependencies", "fst"][..]),
            ("fuzz/Cargo.toml", &["dependencies", "fst"][..]),
        ] {
            let table = read_toml(manifest);
            let req = get(&table, path).as_str();
            assert_eq!(req, Some(pin.as_str()), "{manifest}: {how}");
        }
        let audited = [
            FST_AUDITED.to_owned(),
            "registry+https://github.com/rust-lang/crates.io-index".to_owned(),
            FST_AUDITED_CHECKSUM.to_owned(),
        ];
        for lockfile in ["Cargo.lock", "fuzz/Cargo.lock"] {
            assert_eq!(
                locked(lockfile, "fst"),
                std::slice::from_ref(&audited),
                "{lockfile}: {how}"
            );
        }
        let module = std::fs::read_to_string(
            root().join("crates/persia-engine/src/segment/read/fst_check.rs"),
        )
        .unwrap();
        assert!(
            module.contains(&format!("audited against `fst` {FST_AUDITED}")),
            "fst_check.rs does not name the audited version {FST_AUDITED}"
        );
    }

    // --- Dev environment (ROADMAP 2.5.1) ---

    /// `name[:tag]@sha256:<64 lowercase hex>`: a tag alone can be moved or deleted upstream.
    fn is_pinned(image: &str) -> bool {
        image.split_once("@sha256:").is_some_and(|(name, digest)| {
            !name.is_empty()
                && digest.len() == 64
                && digest
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        })
    }

    #[test]
    fn pin_check_rejects_tags_and_bad_digests() {
        let digest = "0123456789abcdef".repeat(4);
        assert!(is_pinned(&format!("a/b:1@sha256:{digest}")));
        assert!(is_pinned(&format!("a/b@sha256:{digest}")));
        assert!(!is_pinned("a/b:1"));
        assert!(!is_pinned("a/b:latest"));
        assert!(!is_pinned(&format!("@sha256:{digest}")));
        assert!(!is_pinned(&format!("a/b:1@sha256:{}", "0".repeat(63))));
        assert!(!is_pinned(&format!(
            "a/b:1@sha256:{}",
            digest.to_uppercase()
        )));
    }

    #[test]
    fn compose_images_are_pinned_by_digest() {
        let listing = git(&["ls-files", "--cached", "--others", "--exclude-standard"]);
        let files: Vec<String> = String::from_utf8(listing.stdout)
            .unwrap()
            .lines()
            .filter(|f| {
                let path = Path::new(f);
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                (stem.starts_with("docker-compose") || stem.starts_with("compose"))
                    && (ext.eq_ignore_ascii_case("yml") || ext.eq_ignore_ascii_case("yaml"))
            })
            .map(str::to_owned)
            .collect();
        assert!(
            files.iter().any(|f| f == "docker-compose.dev.yml"),
            "{files:?}"
        );
        for file in files {
            let text = std::fs::read_to_string(root().join(&file)).unwrap();
            let images: Vec<&str> = text
                .lines()
                .filter_map(|l| l.trim().strip_prefix("image:"))
                .map(|i| {
                    let value = i.split_once(" #").map_or(i, |(v, _)| v);
                    value.trim().trim_matches(['"', '\''])
                })
                .collect();
            // A service built from this repository (`build:`) names no image: docker-compose.yml (ROADMAP 11.5.2).
            let builds = text
                .lines()
                .filter(|l| l.trim().starts_with("build:"))
                .count();
            assert_ne!(images.len() + builds, 0, "{file}: no images");
            for image in images {
                assert!(is_pinned(image), "{file}: {image} is not pinned by digest");
            }
        }
    }

    /// The Dockerfile (ROADMAP 13.0.14; SPEC §14 "The image"): every base image is pinned by digest, the builder is
    /// the official Rust image at the channel rust-toolchain.toml pins (that file is left out of the build context,
    /// so nothing else says which Rust builds the image), the binary is built with `--locked`, the last stage runs
    /// as the numeric non-root user, and no stage declares a HEALTHCHECK. `just image` tests the image itself;
    /// this holds what a bump can break.
    #[test]
    fn dockerfile_is_pinned_and_built_with_the_pinned_rust() {
        let text = std::fs::read_to_string(root().join("Dockerfile")).unwrap();
        let instructions: Vec<(&str, &str)> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once(' '))
            .collect();
        let images: Vec<&str> = instructions
            .iter()
            .filter(|(name, _)| *name == "FROM")
            .filter_map(|(_, rest)| rest.split_whitespace().next())
            .collect();
        let [builder, runtime] = images.as_slice() else {
            panic!("two stages: {images:?}");
        };
        for image in [builder, runtime] {
            assert!(
                is_pinned(image),
                "Dockerfile: {image} is not pinned by digest"
            );
        }
        let channel = get(&read_toml("rust-toolchain.toml"), &["toolchain", "channel"])
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            builder.starts_with(&format!("rust:{channel}-")),
            "Dockerfile builds with {builder}, rust-toolchain.toml pins {channel}: change them together"
        );
        assert!(
            runtime.starts_with("gcr.io/distroless/cc-debian12:nonroot@"),
            "{runtime}"
        );
        let users: Vec<&str> = instructions
            .iter()
            .filter(|(name, _)| *name == "USER")
            .map(|(_, rest)| *rest)
            .collect();
        assert_eq!(users, ["65532:65532"], "the user of the last stage");
        assert!(
            !instructions.iter().any(|(name, _)| *name == "HEALTHCHECK"),
            "the image has no shell to probe with: the probes are /livez and /readyz"
        );
        // The binary is built from the lock file as it is committed: a build that may resolve again is another one.
        let builds: Vec<&str> = instructions
            .iter()
            .filter(|(name, rest)| *name == "RUN" && rest.contains("cargo build"))
            .map(|(_, rest)| *rest)
            .collect();
        assert!(
            !builds.is_empty() && builds.iter().all(|build| build.contains(" --locked ")),
            "the image's binary is built with --locked: {builds:?}"
        );

        // The build context: everything out, and never the toolchain file, which would make rustup download.
        let ignored = std::fs::read_to_string(root().join(".dockerignore")).unwrap();
        let patterns: Vec<&str> = ignored
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        assert_eq!(patterns.first(), Some(&"*"), "{patterns:?}");
        assert!(!patterns.contains(&"!rust-toolchain.toml"), "{patterns:?}");
        for needed in ["!Cargo.toml", "!Cargo.lock", "!crates/", "!xtask/"] {
            assert!(patterns.contains(&needed), "{needed}: {patterns:?}");
        }
    }

    #[test]
    fn source_is_lf_text() {
        assert_eq!(attr("crates/persia/src/lib.rs", "eol"), "lf");
        assert_eq!(attr("crates/persia/src/lib.rs", "text"), "auto");
    }

    // --- README status (CLAUDE.md "Progress") ---

    /// The README's progress blocks match what `cargo xtask progress` renders from ROADMAP.md and the history,
    /// so the README cannot claim a count PROGRESS.md does not.
    #[test]
    fn readme_progress_matches_progress_md() {
        use crate::progress::{parse_history, parse_roadmap, readme};
        let read = |rel: &str| std::fs::read_to_string(root().join(rel)).unwrap();
        let milestones = parse_roadmap(&read("ROADMAP.md")).unwrap();
        let history = parse_history(&read("docs/progress-history.csv")).unwrap();
        let current = read("README.md");
        let expected = readme::apply(&current, &milestones, &history).unwrap();
        assert!(
            current == expected,
            "README.md's progress blocks are stale. Run: cargo xtask progress --record"
        );
    }

    /// The README quickstart is exactly the code `readme_quickstart.rs` runs, so the README cannot show calls, or a
    /// control flow, the test does not run. The test's own code (the attributes, a temporary path, the typo check)
    /// sits between `// readme: hidden` and `// readme: shown` and is left out; comments and whitespace are ignored
    /// (rustfmt lays the two out differently); the README's `"app.persia"` is the test's `&path` and its `main` the
    /// test function. Everything else, braces and semicolons included, must be equal.
    #[test]
    fn readme_quickstart_is_the_tested_one() {
        let read = |rel: &str| std::fs::read_to_string(root().join(rel)).unwrap();
        let readme = read("README.md");
        let section = readme
            .split_once("### Index documents and search them")
            .expect("README.md: quickstart heading")
            .1;
        let block = section
            .split_once("```rust\n")
            .and_then(|(_, rest)| rest.split_once("\n```"))
            .expect("README.md: quickstart rust block")
            .0;
        // The code without comments, whitespace, or the test's hidden regions.
        let code = |text: &str| -> String {
            let mut shown = true;
            let mut out = String::new();
            for line in text.lines() {
                match line.trim() {
                    "// readme: hidden" => shown = false,
                    "// readme: shown" => shown = true,
                    t if !shown || t.starts_with("//") => {}
                    _ => out.extend(
                        line.split_once("// ")
                            .map_or(line, |(code, _)| code)
                            .chars()
                            .filter(|c| !c.is_whitespace()),
                    ),
                }
            }
            out
        };
        let want = code(
            &block
                .replace("\"app.persia\"", "&path")
                .replace("fn main()", "fn readme_quickstart()"),
        );
        let have = code(&read("crates/persia-engine/tests/readme_quickstart.rs"));
        assert!(
            want.len() > 500,
            "README quickstart: too little code parsed"
        );
        let at = want
            .chars()
            .zip(have.chars())
            .take_while(|(a, b)| a == b)
            .count();
        assert!(
            want == have,
            "README quickstart and readme_quickstart.rs differ after {} equal characters:\nREADME: {}\ntest:   {}",
            at,
            want.chars()
                .skip(at.saturating_sub(40))
                .take(100)
                .collect::<String>(),
            have.chars()
                .skip(at.saturating_sub(40))
                .take(100)
                .collect::<String>()
        );
    }
}
