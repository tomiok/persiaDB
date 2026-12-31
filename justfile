# Developer entry points (ROADMAP 0.3.1). `just` lists recipes; `just check` mirrors CI.
# Toolchain comes from rust-toolchain.toml.

# Dated nightly for Miri and fuzzing (single source of truth)
nightly := `cat .github/nightly-toolchain`

# Show available recipes
default:
    @just --list

# Format all code
fmt:
    cargo fmt --all
    cargo fmt --manifest-path fuzz/Cargo.toml --all

# shellcheck + actionlint (scripts, workflows), PSScriptAnalyzer (PowerShell scripts), fmt check, clippy with warnings as errors (workspace and fuzz/)
lint:
    # scripts/*.sh and .github/workflows/ with the pinned shellcheck and actionlint, downloaded once into
    # target/tools and checked against their SHA-256; see the lint job in .github/workflows/ci.yml (ROADMAP 10.5.24)
    bash scripts/lint.sh
    # scripts/*.ps1 with PSScriptAnalyzer and the PowerShell it runs on, both pinned the same way (ROADMAP 10.5.7)
    bash scripts/powershell.sh
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets --all-features -- -D warnings
    # persia's lib with the feature sets a user, the CLI and the fuzz targets build; see the lint job in
    # .github/workflows/ci.yml (ROADMAP 10.1.40)
    cargo clippy -p persia --lib -- -D warnings
    cargo clippy -p persia --lib --features async -- -D warnings
    cargo clippy -p persia --lib --features internal -- -D warnings
    cargo fmt --manifest-path fuzz/Cargo.toml --all -- --check
    # `--locked`: a stale fuzz/Cargo.lock fails here, naming the file, as in the lint job (ROADMAP 10.5.53)
    cargo clippy --manifest-path fuzz/Cargo.toml --all-targets --locked -- -D warnings

# Unit + property tests (fast suite)
test:
    cargo test --workspace
    # persia-engine's search counters (ROADMAP 0.6.14): nothing in the workspace turns on its `test-hooks`, so these
    # suites (or their counter assertions) compile to nothing above. CI's test job runs the same line; a new suite
    # gated on the feature joins it here and there, which `cargo xtask test-hooks` checks (ROADMAP 0.6.15).
    cargo test -p persia-engine --features test-hooks --test fst_checks_counted --test search_counters --test read_ahead_errors
    # The guide doctests with persia's public features only; see the test job in .github/workflows/ci.yml
    cargo test -p persia-docs
    # The examples, each a whole program that asserts what it shows (ROADMAP 10.3.2); CI's test job runs the same
    cargo run -p persia --example quickstart
    cargo run -p persia --example products_search
    cargo run -p persia --example blobs
    cargo run -p persia --example relaxation_demo

# Extended property tests (what nightly CI runs)
test-slow:
    PROPTEST_CASES=10000 cargo test --workspace --features slow --release

# The server's suite as the nightly runs it: optimized, with its slow tests (ROADMAP 13.0.57). For a change of
# persia-server, before its pull request: CI tests a pull request in a debug build only, where a test that needs a
# call to last can pass and fail the nightly
server-release:
    cargo test -p persia-server --features slow --release --no-fail-fast

# Dependency direction/allowlist, script tests, PROGRESS.md and fixture freshness, `just miri` filters, the `test-hooks`
# suites `test` names (ROADMAP 0.6.15), the Unicode tables a build may analyze with (ROADMAP 10.5.13), the public-API
# snapshot and every public item's doctest (ROADMAP 10.3.1)
repo-checks:
    cargo xtask check-deps
    cargo xtask progress --check
    cargo xtask fixtures --check
    cargo xtask proto --check
    cargo xtask miri-filters
    cargo xtask test-hooks
    # persia-analysis does not compile with a unicode-segmentation or unicode-normalization at another Unicode version
    # (probe builds under target/unicode-tables/; ROADMAP 10.5.13, ADR-0025 decision 4)
    cargo xtask unicode-tables
    cargo xtask public-api --check
    # The standard library's tables are reported, not checked (ROADMAP 10.5.13, ADR-0025 decision 4). With the pinned
    # toolchain, `test` runs these tests and they show that nothing is reported. The warning side is a probe build
    # (ROADMAP 10.5.19, ADR-0025 decision 5): since the analyzers moved to 18.0.0 the std of every toolchain the
    # repository uses (the pin, the MSRV, the dated nightly) is at `persia_analysis::UNICODE_VERSION`, so `--cfg
    # persia_unicode_report_probe` makes the report read std as at a version no Rust carries, an open logs the one
    # warning and `persia` prints it, and the unit test of the sentence runs its probe side. The flag rebuilds every crate, so the
    # probe has its own target directory. PERSIA_EXPECT_UNICODE_REPORT makes the tests fail if the build has nothing
    # to report, as when the flag did not reach it
    RUSTFLAGS='--cfg persia_unicode_report_probe' CARGO_TARGET_DIR=target/unicode-report-probe PERSIA_EXPECT_UNICODE_REPORT=1 cargo test -p persia-engine --no-fail-fast --test unicode_tables_report --test unicode_tables_report_open
    RUSTFLAGS='--cfg persia_unicode_report_probe' CARGO_TARGET_DIR=target/unicode-report-probe PERSIA_EXPECT_UNICODE_REPORT=1 cargo test -p persia-cli --test unicode_tables_warning
    RUSTFLAGS='--cfg persia_unicode_report_probe' CARGO_TARGET_DIR=target/unicode-report-probe cargo test -p persia-analysis --lib unicode::tests

# Miri covers persia-format and the pure parsers of persia-engine (ROADMAP 0.6.6): documents (CBOR, datetimes),
# tombstone sidecars, segment section kinds, norms, the FST check, the manifest codec, WAL chunks and the document
# encoding, and persia-blob's hasher, chunker and blob manifest (sha2 falls back to its software backend under Miri;
# the blob manifest's byte sweeps in `tests/manifest.rs` read fixtures and run proptests, so only its doctests run).
# Left out: property tests and fixture readers that open files (Miri's isolation has no filesystem: proptest's
# failure persistence calls `getcwd`), exhaustive sweeps that take minutes interpreted (each over 90 s), and tests that
# build `MAX_DOCUMENT_LEN` (16 MiB) inputs (filling one takes over 15 min interpreted), and a test that needs a thread
# spawn to fail (it asks for a 2^62-byte stack, a size Miri does not apply), the bound on how many parallel jobs start
# after a failure (it depends on scheduling, and Miri pauses threads anywhere; ROADMAP 35.3.3 (v1.1) will check it), the
# bound after a panic (its jobs spin on a 2 s `Instant` deadline, which Miri's virtual clock could pass first), and
# the pack store's tests (a `PackStore` draws its `pack_id` from the real-time clock, which Miri's isolation lacks; the
# pack's codecs, `pack::layout`, run). Native runs cover all of those.
# CI runs this recipe.

# Package every published crate and build each package the way crates.io will (ROADMAP 10.5.1, ADR-0076): the
# workspace's members resolve against each other locally, so no crate needs to be on crates.io first. Uploads nothing,
# needs no token, and skips the members that write `publish = false`. CI's `publish-dry-run` job runs this recipe.
publish-dry-run:
    cargo publish --dry-run --workspace --locked

# `cargo test` in `persia`'s package, as someone who unpacks the published crate runs it (ROADMAP 10.5.14, ADR-0076):
# `cargo package` strips the dev-dependency through which the workspace turns on `test-hooks` and `async` for
# `persia`'s tests, so there every suite, unit test and doctest that needs a feature must be gated on it. Packages
# `persia` and the crates it is built from, as committed (like `publish-dry-run`, `cargo package` refuses uncommitted
# changes: `just package-tests --allow-dirty` packages the working tree), unpacks them under `target/package/tests/`,
# and runs `cargo test` with the default features, then type-checks every target with each other set of `persia`'s
# features but `slow`, so a gate that leaves out a feature its suite needs fails. The unpacked crates stand in
# for crates.io, where none is yet (a `[patch]` passed with `--config`). Uploads nothing, needs no token. CI's
# `package-tests` job runs this recipe.
package-tests *package_args:
    #!/usr/bin/env bash
    set -euo pipefail
    # The published crates `persia` is built from, normal and dev-dependencies.
    blocks=(persia-format persia-storage persia-analysis persia-engine persia-blob)
    version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
    pin="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
    if [ -z "$version" ] || [ -z "$pin" ] || [ "$(printf '%s\n' "$version" | wc -l | tr -d ' ')" != 1 ]; then
        echo "package-tests: expected one version in Cargo.toml and one channel in rust-toolchain.toml" >&2
        exit 1
    fi
    # The unpacked crate is outside the workspace, and may be outside the repository (CARGO_TARGET_DIR).
    export RUSTUP_TOOLCHAIN="$pin"
    target="$(cargo metadata --format-version 1 --no-deps --locked | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')"
    test -n "$target"
    packages=()
    for name in persia "${blocks[@]}"; do packages+=(-p "$name"); done
    cargo package "${packages[@]}" --no-verify --locked {{ package_args }}
    # Under `target/package`, where `cargo package` unpacks what it verifies: cargo looks for no workspace above that
    # directory, so the unpacked `persia` is a workspace of its own.
    dir="$target/package/tests"
    mkdir -p "$dir"
    patch="$dir/patch.toml"
    echo '[patch.crates-io]' > "$patch"
    for name in persia "${blocks[@]}"; do
        rm -rf "${dir:?}/$name-$version"
        # `-m`: the files get the time of this run, not the fixed time `cargo package` gives every file, which would
        # make cargo take a build of an older package in `$dir/target` for a fresh one.
        tar -xzmf "$target/package/$name-$version.crate" -C "$dir"
        if [ "$name" != persia ]; then
            echo "$name = { path = \"$dir/$name-$version\" }" >> "$patch"
            # A patched crate has no registry source in a lock file. Without these two lines the packaged Cargo.lock
            # is the one cargo would write, so `--locked` holds every other crate to the version the package ships.
            sed -i.bak "/^name = \"$name\"\$/,/^\$/ { /^source = /d; /^checksum = /d; }" "$dir/persia-$version/Cargo.lock"
        fi
    done
    rm -f "$dir/persia-$version/Cargo.lock.bak"
    export CARGO_TARGET_DIR="$dir/target"
    cd "$dir/persia-$version"
    run() {
        echo "package-tests: cargo $*"
        cargo "$@" --locked --config "$patch"
    }
    # What the package's user runs. The suites gated on a feature compile to nothing here.
    run test
    # A gate names every feature its suite needs: with each other set of features but `slow` (`test-hooks` implies
    # `internal`), what is not gated out still builds, benches included; with the last, the set the workspace's test
    # runs have, every suite builds from the package's files. A new feature of `persia` adds its sets here.
    for features in async internal async,internal test-hooks test-hooks,async; do
        run check --all-targets --features "$features"
    done

# ROADMAP 10.5.12: the pinned cargo-semver-checks, downloaded once into target/tools, needs the network (crates.io); CI's
# `semver` job runs the same line, and scripts/semver.sh says how the bump is read.
# persia's API against its release on crates.io: fails a break without the bump docs/stability.md requires
semver:
    bash scripts/semver.sh

# Release archives of this machine's target (ROADMAP 10.5.3). scripts/dist.sh builds `persia` and `persia-server`,
# archives each with LICENSE and NOTICE under target/dist/, and runs each from its archive to compare its `--version`
# line with the workspace's version. .github/workflows/release.yml runs it on a runner of each target, then writes the
# checksum file and the signatures (ROADMAP 10.5.4); only that workflow, on a version tag, publishes anything.
# On Linux it fails on a machine whose glibc is newer than the floor the archives declare (docs/releasing.md).
dist:
    bash scripts/dist.sh package

# The two repository settings that decide who may make a release (ROADMAP 10.5.23; docs/releasing.md, "Who may make a
# release"): the tag rulesets and immutable releases, as GitHub's API answers the maintainer's `gh`. It only reads.
# `just release-settings --check` fails unless they are the ones decided there: the checklist runs it before a tag.
release-settings *args:
    cargo xtask release-settings {{ args }}

# Check every target of the workspace with the MSRV toolchain (`rust-version` in Cargo.toml), and run the tests with it
# when it is not the pinned toolchain (ROADMAP 10.5.10, ADR-0075: while they are equal, `test` already runs them on it).
# CI's `msrv` job runs this recipe.
msrv:
    #!/usr/bin/env bash
    set -euo pipefail
    msrv="$(sed -n 's/^rust-version = "\(.*\)"$/\1/p' Cargo.toml)"
    pin="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
    if [ -z "$msrv" ] || [ -z "$pin" ] || [ "$(printf '%s\n' "$msrv" | wc -l | tr -d ' ')" != 1 ]; then
        echo "msrv: expected one rust-version in Cargo.toml and one channel in rust-toolchain.toml" >&2
        exit 1
    fi
    echo "MSRV $msrv, pinned toolchain $pin"
    rustup toolchain install "$msrv" --profile minimal
    cargo "+$msrv" check --workspace --all-targets --all-features --locked
    if [ "$msrv" != "$pin" ]; then
        cargo "+$msrv" test --workspace --locked
    else
        echo 'The MSRV is the pinned toolchain: `just test` (the test job in CI) runs the suite on it.'
    fi

# Regenerate crates/persia/public-api.txt, the public API of `persia` (ROADMAP 10.1.12; rustdoc JSON, needs the dated nightly);
# also fails when a listed item lacks a doctest (ROADMAP 10.3.1, ADR-0063)
public-api:
    cargo xtask public-api

# Undefined-behavior check under Miri: persia-format, the engine's pure parsers and persia-blob (needs the dated nightly)
miri:
    #!/usr/bin/env bash
    # Each line has a time budget in seconds (ROADMAP 0.6.10): the recipe prints each line's time against it, and a line
    # over its budget fails the recipe once every line has run, naming its ten slowest tests by libtest's `--report-time`
    # (Miri's clock under isolation, so a ranking, not wall seconds). Rule: 1.5 times the slower of the line's time on a
    # developer machine and on CI's runner (main, 2026-12-11), rounded up to a whole minute, at least 60 s. Those times,
    # local / CI: format lib 339 / 342 s, format doc 9 / 11 s, engine lib 465 / 551 s, codecs 293 / 290 s, blob lib
    # 174 / 181 s, blob doc 1 / 3 s. A line that outgrows its budget is shrunk or skipped in its own PR, or its budget is
    # raised there with the new times and the same rule.
    set -euo pipefail
    over=()
    # `line <budget> <command>`: runs one `cargo miri test` line with libtest's per-test times (`--report-time`, a
    # nightly flag), prints how long the line took against its budget in seconds, and, past the budget, names its ten
    # slowest tests and fails the recipe once every line has run. A test failure stops the recipe at once.
    line() {
        local budget=$1 log start took status=0
        shift
        log=$(mktemp)
        local cmd=("$@")
        if [[ " $* " == *" -- "* ]]; then cmd+=(-Z unstable-options --report-time); else cmd+=(-- -Z unstable-options --report-time); fi
        echo "${cmd[*]}"
        start=$SECONDS
        "${cmd[@]}" 2>&1 | tee "$log" || status=$?
        took=$((SECONDS - start))
        echo "just miri: ${took} s of its ${budget} s budget: $*"
        if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
            echo "| ${took} s | ${budget} s | \`$*\` |" >> "$GITHUB_STEP_SUMMARY"
        fi
        if ((status != 0)); then
            rm -f "$log"
            exit "$status"
        fi
        if ((took > budget)); then
            over+=("$*")
            echo "just miri: over its budget; its slowest tests (libtest's times, on Miri's clock under isolation):"
            sed -nE 's/^test (.*) \.\.\. ok <([0-9.]+)s>$/  \2 s  \1/p' "$log" | sort -rn | sed -n '1,10p'
        fi
        rm -f "$log"
    }
    if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
        printf '| took | budget | line |\n|--:|--:|---|\n' >> "$GITHUB_STEP_SUMMARY"
    fi
    line 540 cargo +{{ nightly }} miri test -p persia-format --lib
    line 60 cargo +{{ nightly }} miri test -p persia-format --doc
    line 840 cargo +{{ nightly }} miri test -p persia-engine --lib -- document:: tombstone:: segment::kind segment::norms segment::read::fst_check {{ miri_engine_lib_skips }}
    line 480 cargo +{{ nightly }} miri test -p persia-engine --test manifest --test wal --test document_encoding -- {{ miri_engine_codec_skips }}
    line 300 cargo +{{ nightly }} miri test -p persia-blob --lib -- {{ miri_blob_lib_skips }}
    line 60 cargo +{{ nightly }} miri test -p persia-blob --doc
    if ((${#over[@]} > 0)); then
        printf 'just miri: over budget: %s\n' "${over[@]}"
        exit 1
    fi

# Tests `just miri` leaves out of the engine parsers and persia-blob, by reason (see the recipe). `--skip` matches substrings, so each
# names exactly one test, and each filter selects at least one: `cargo xtask miri-filters` checks both (ROADMAP 0.6.9).
miri_blob_lib_skips := "--skip a_frame_longer_than_its_kind_allows_is_corrupt_before_its_read --skip split_matches_one_shot --skip ranges_tile_the_blob --skip agrees_with_blob_ref --skip independent_of_how_bytes_arrive --skip known_vectors --skip chunk_buffers_hold_little_spare_capacity --skip large_chunks_span_many_reads --skip resuming_at_any_boundary_matches_the_whole --skip every_key_parses_back --skip a_key_with_one_letter_recased_does_not_parse --skip a_parsed_key_is_canonical --skip threads_that_fail_to_spawn_leave_the_jobs_to_the_caller --skip a_chunk_frame_that_does_not_match_its_manifest_is_corrupt --skip a_range_that_crosses_the_end_of_the_window_is_read_with_pread --skip a_staged_chunk_past_the_window_is_read_with_pread --skip mapped_reads_follow_each_bind_and_serve_committed_chunks_from_the_window --skip an_error_before_any_write_does_not_poison --skip a_damaged_chunk_frame_read_from_the_window_is_corrupt --skip chunks_read_from_the_window_are_slices_of_it --skip crc32c_combine_matches_any_split --skip a_rewrite_maps_the_new_file_and_reads_come_from_it --skip a_rewrite_whose_remap_fails_reads_the_new_file_with_pread --skip a_replaced_pack_keeps_the_readers_mapping_and_a_reopen_starts_unmapped --skip a_reopen_maps_the_replacement_when_the_handle_maps_on_reopen --skip a_declined_mapping_reads_with_pread_and_is_no_failure --skip a_mapped_read_only_store_hands_out_no_handle_that_writes --skip few_jobs_start_after_a_failure_under_native_scheduling --skip few_jobs_start_after_a_panic_under_native_scheduling"
miri_engine_lib_skips := "--skip format_parses_back_across_the_range --skip every_single_byte_flip_never_panics --skip every_written_fst_passes --skip every_map_the_writer_builds_passes --skip narrow_and_wide_passes_agree_and_ranks_match_a_stream --skip paths_longer_than_the_bound_are_rejected --skip truncations_are_rejected --skip norms::tests::monotonic --skip rounds_down_by_under_an_eighth --skip the_least_length_is_never_above_the_text"
miri_engine_codec_skips := "--skip a_diff_planned_on_an_older_manifest_applies_iff_its_segments_are_unchanged --skip any_json_form_with_every_option_reads_back --skip apply_accepts_only_valid_transitions --skip arbitrary_bytes_never_panic --skip commit_chains_round_trip --skip damaged_manifests_never_panic --skip diff_between_any_two_manifests_is_sound --skip golden_fixtures_decode_and_reencode_byte_for_byte --skip golden_fixtures_decode_reencode_and_replay --skip constructors_accept_exactly_valid_names --skip generated_chunks_detect_truncation_and_bit_flips --skip records_round_trip_and_reencode_identically --skip writer_matches_its_model --skip every_truncation_is_unexpected_eof --skip exactly_one_encoding --skip head_damage_is_rejected_or_canonical --skip every_bit_flip_is_rejected_or_canonical --skip every_bit_flip_is_corrupt --skip every_resealed_bit_flip_is_rejected_or_reencodes_to_itself --skip every_resealed_body_truncation_is_unexpected_eof --skip a_fault_at_every_call_poisons_the_writer --skip each_corruption_is_reported_at_its_offset --skip ids_and_payloads_at_their_limits_decode --skip truncating_at_every_byte --skip decoder_limits --skip every_non_canonical_rewrite --skip hostile_nesting_on_decode --skip hostile_nesting_on_validate --skip rotation_closes_chunks_at_the_target_and_keeps_order --skip a_stored_schema_leaving_any_option_to_defaults_is_corrupt --skip every_strict_prefix_is_corrupt --skip encoded_id_bounds_the_input_at_max_document_len --skip the_id_reads_without_the_schema"

# Licenses, advisories, banned engines (workspace and fuzz/Cargo.lock), and benches/compare with its own deny.toml
# (bans, licenses and sources, as CI's deny job checks it; Tantivy is allowed there). `--locked`: a lock file that no
# longer matches the manifests fails, naming the file, as in CI's deny job (ROADMAP 10.5.53)
deny:
    cargo deny --locked check
    cargo deny --manifest-path fuzz/Cargo.toml --locked check
    cargo deny --manifest-path benches/compare/Cargo.toml --all-features --locked check bans licenses sources

# What CI runs on every pull request, in CI order, except its `miri`, `msrv`, `publish-dry-run` and `package-tests`
# jobs (`just miri`, `just msrv`, `just publish-dry-run`, `just package-tests`), which take longer, `test-windows`, and
# the `install` and `binstall` jobs, which install the newest Release and the Release of the workspace's version, and
# the `brew` job, which installs from the Homebrew tap, and the `emulators` job (`just integration`), which needs Docker.
# Needs the network (`semver` reads crates.io).
check: lint test semver repo-checks deny

# Comparison datasets: fetch MS MARCO (pass --accept-msmarco-terms after reading datasets/MANIFEST.md), verify,
# split into the tiers and generate the queries; then check them against the committed pins
compare-data accept="":
    benches/compare/datasets/fetch.sh {{ accept }}
    cargo build --release --manifest-path benches/compare/Cargo.toml --workspace
    cd benches/compare && ./target/release/compare prepare --tiers 200k,500k,1m
    cd benches/compare && for t in 200k 500k 1m; do ./target/release/compare gen-queries --corpus data/msmarco/$t/corpus.jsonl --out data/msmarco/$t/queries-1.jsonl --seed 1 --per-kind 200; done
    cd benches/compare && for t in 200k 500k 1m; do grep -v '^#' datasets/checksums/$t.sha256 | (cd data/msmarco/$t && sha256sum -c -); done

# One comparison run on a tier (benches/compare/README.md "Run protocol"): build, run, verdict
compare tier="200k" engines="persia,tantivy" *args="":
    cargo build --release -p persia-cli
    cargo build --release --manifest-path benches/compare/Cargo.toml --workspace
    cd benches/compare && ./target/release/compare run --tier {{ tier }} --engines {{ engines }} {{ args }}

# Regenerate the golden container fixtures of the current format version (crates/persia-format/tests/fixtures/format/v<major>.<minor>/);
# a released version (RELEASED in xtask/src/fixtures.rs) only gets the files it lacks, never a rewrite
fixtures:
    cargo xtask fixtures

# Regenerate PROGRESS.md and record today's snapshot (after ticking a ROADMAP leaf)
progress:
    cargo xtask progress --record

# Fuzz one target for N seconds (dated nightly). New inputs go to the git-ignored fuzz/corpus-local/;
# committed seeds in fuzz/corpus/ are only read (minimize with `cargo fuzz cmin` before adding any)
fuzz target seconds="60":
    @test -d fuzz || { echo "no fuzz/ crate yet (ROADMAP 0.2.3.2)"; exit 1; }
    mkdir -p fuzz/corpus-local/{{ target }} fuzz/corpus/{{ target }}
    cd fuzz && cargo +{{ nightly }} fuzz run {{ target }} corpus-local/{{ target }} corpus/{{ target }} -- -max_total_time={{ seconds }}

# Criterion benchmarks (optionally one package)
bench package="persia-engine":
    cargo bench -p {{ package }}

# Line coverage report (what nightly CI uploads); needs cargo-llvm-cov and the llvm-tools component
coverage:
    cargo llvm-cov --workspace --html

# The cloud backends against MinIO, fake-gcs-server and Azurite (ROADMAP 12.2.4; needs Docker; not in `check`)
integration:
    bash scripts/emulators.sh

# Build the image of persia-server from the Dockerfile and test it: non-root on a read-only root filesystem, a
# probe, a call with a key and one without, SIGTERM (scripts/image.sh; needs Docker and the network; not in `check`;
# nothing is pushed). PERSIA_IMAGE_JOBS=2 bounds cargo's jobs inside the build
image:
    bash scripts/image.sh

# Start the cloud-storage emulators in the background (docker-compose.dev.yml; needs Docker)
dev-up:
    docker compose -f docker-compose.dev.yml up -d

# Stop the emulators and drop their data
dev-down:
    docker compose -f docker-compose.dev.yml down --volumes
