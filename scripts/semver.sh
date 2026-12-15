#!/usr/bin/env bash
# The semver check of `persia`'s public API (ROADMAP 10.5.12): cargo-semver-checks compares the API of the `persia`
# crate in this tree with a release of `persia` on crates.io (the baseline), and fails a change that breaks it
# without the version bump docs/stability.md requires. It complements the snapshot `crates/persia/public-api.txt`
# (ROADMAP 10.1.12), which shows that the surface changed, not whether the change breaks a caller. CI's `semver` job
# and `just semver` (so `just check`) run this file with no argument.
#
#   scripts/semver.sh          download the pinned cargo-semver-checks (as `tool` does) and run it on `persia`
#   scripts/semver.sh tool     download the pinned cargo-semver-checks into target/tools (or $SEMVER_TOOLS), checked
#                              against its SHA-256, unpack it and print its path
#
# Which bump the change needs (docs/stability.md, with Cargo's rule: before 1.0 the minor is in the place of the
# major, and a pre-release such as `0.1.0-alpha` promises nothing to its normal version `0.1.0`) depends on the
# workspace's version. Between two releases it stays the last release's (`cargo test -p xtask` holds it to a released
# section of CHANGELOG.md), and the release PR raises it (docs/releasing.md, steps 1 and 3):
#
# - **The workspace's version is released** (on crates.io, not yanked), the case of every pull request between two
#   releases. The bump the next release will carry is what the section `[Unreleased]` of CHANGELOG.md declares: with
#   an entry `- **Breaking** (...)` whose list of crates names `persia`, a break (the next release raises the minor
#   before 1.0, the major after), and the change is checked as a major release, which may break anything; without
#   one, the change is checked as a minor release, which may add to the API and may not break it, so a change that
#   breaks it fails until its pull request declares the break. Once one is declared, nothing more is checked until the
#   release: each later break needs its own entry, which review sees. The bump is given with `--release-type`: of two
#   equal versions the tool would assume the smallest next one, which from a pre-release such as `0.1.0-alpha` is a
#   major release (nothing checked), from `0.y.z` a minor one and from `x.y.z` a patch.
# - **It is not released**, the release PR: the tool picks the baseline itself, the newest version on crates.io not
#   newer than the workspace's that is neither a pre-release nor yanked (when there is none, the newest not newer:
#   today `0.1.0-alpha`), and reads the bump from the two versions, so a release whose version does not carry the
#   bump its breaks need fails; a major one (`0.2.0` to `0.3.0`) checks nothing more. From a pre-release baseline
#   (`0.1.0-alpha`, the only release today) the tool reads its normal version and a later pre-release of it
#   (`0.1.0`, `0.1.0-alpha.2`) as a major release (SemVer: a pre-release promises nothing), so that release PR
#   checks nothing, and its bump is the maintainer's to read from the changelog (docs/releasing.md, step 1). Between
#   the merge of the release PR and the release, a pull request may declare a break of the next release in
#   `[Unreleased]`: it is then checked as a major release. A yanked version is not a release here.
#
# Covered is the surface docs/stability.md covers: `persia` with its default features and `async`, never `internal`
# or `test-hooks` (the tool would turn those on by default), and not items marked `#[doc(hidden)]`.
#
# The items `persia` re-exports from its own dependencies (`Document`, `CollectionSchema`, the query and relaxation
# types, `BlobRef`; ADR-0063 item 4) are part of that surface, and cargo-semver-checks does not follow a re-export into
# another crate (it passed a removed `Document::insert_extra`, measured with 0.52.0). So the released workspace
# version is also checked a second way (ROADMAP 10.5.29): the snapshot `crates/persia/public-api.txt` of this tree
# (which CI's `repo-checks` job holds to the source) is compared with the one inside the release's package on
# crates.io, checked against the index's SHA-256 of that package. A line of the release's snapshot that this one no
# longer has (an item, field, variant, method, trait impl or signature removed or changed, a re-export dropped) is a
# break, as is a variant added to an enum, or a field added to a variant, that the release's snapshot shows without
# `#[non_exhaustive]`, and a field added to a struct the release's snapshot shows as buildable by a caller's struct
# literal (ROADMAP 10.5.33): neither `#[non_exhaustive]` nor marked `{ /* private fields */ }`, the mark
# `cargo xtask public-api` writes after a struct with a private field. They fail unless `[Unreleased]` declares a
# break of `persia`, the same rule as the tool's. It covers the whole snapshot, `persia`'s own items too (the snapshot
# does not say where an item is defined). What it cannot show, docs/stability.md lists ("How a change is checked"):
# changes the snapshot does not render.
#
# It also fails some changes that break nothing: a renamed parameter, a function made `const`, a new rendering of the
# same signature after a change of the renderer or of the nightly. Those pass through the committed list of accepted
# changes `scripts/semver-accepted.txt` (ROADMAP 10.5.32), not through a declaration: an entry is a line of the
# release's snapshot (`- <line>`) and, on the next line, the line of this tree's snapshot that replaces it
# (`+ <line>`), added by the pull request that makes the change, where review sees it. The check then does not count
# that release line as gone. An entry the change does not need fails the job, declared or not: its release line is
# not gone, or its replacement is not a line this snapshot adds. An entry accepts a gone line, never an added variant
# or field. One that replaces the line of a struct with its marked line (10.5.33) does say that the release's struct
# had a private field, which a snapshot older than the mark, such as 0.1.0-alpha's, does not show: a field added to
# that struct then passes, so review checks that the entry only renders the struct anew. The release PR
# empties the list (docs/releasing.md, step 5): its lines are in the release's snapshot from then on, so while the
# workspace's version is not released the list must have no entry.
#
# The tool is a download pinned here by version and SHA-256, as scripts/lint.sh pins its tools, and a dependency of no
# crate. The SHA-256 of each archive is the digest GitHub's API gives for the release's asset (the release publishes
# no checksum file), which the downloads matched (2026-12-14). A newer pinned toolchain may write rustdoc JSON this
# version cannot read: the tool says so, and the pin moves with the toolchain then. `cargo test -p xtask`
# (xtask/src/repo_checks/semver.rs) holds the pins to their form, CI and the justfile to this file, and runs it with
# stand-ins for curl and for the tool. Written for bash 3.2 (macOS); needs curl, tar, and sha256sum or shasum, and
# the network: crates.io's index and the published crate.
set -euo pipefail

# `<system> <machine>|<target of the archive>|<sha256>`, for each machine (`uname -sm`).
SEMVER_CHECKS_VERSION=0.52.0
SEMVER_CHECKS_ARCHIVES=(
    'Linux x86_64|x86_64-unknown-linux-gnu|3240d156a489369b42e17dddced9cb4bb3e976dc4a84ab1d93e46e47115e0e4b'
    'Linux aarch64|aarch64-unknown-linux-gnu|86fa1e039a2ae58b440cc13e509c1e0667eee53aa561bb1fc13a0854841c62d4'
    'Darwin arm64|aarch64-apple-darwin|5fcfc7bdf38a7c123c0b423d94300814aefd4169cac330423bebcb5383fe8548'
    'Darwin x86_64|x86_64-apple-darwin|c0ca4c5696b8ce3ec6ba1342cede0d91af3ef8884e0e0eec01910052a9f239b1'
)
# The crate checked, the features of the surface docs/stability.md covers (beside the default ones), and the crate's
# file in crates.io's sparse index, which lists every version published with its `yanked` flag.
PACKAGE=persia
FEATURES=async
INDEX=https://index.crates.io/pe/rs/persia
# The packages crates.io serves (`<crates>/<name>/<name>-<version>.crate`), and the snapshot of `persia`'s public API in
# this tree, which its package carries at its root (ROADMAP 10.1.12, 10.5.29).
CRATES=https://static.crates.io/crates
SNAPSHOT=crates/persia/public-api.txt
# The changes of the snapshot that break no caller, accepted without a declaration (ROADMAP 10.5.32).
ACCEPTED=scripts/semver-accepted.txt

cd "$(dirname "$0")/.."

die() {
    echo "semver: $*" >&2
    exit 1
}

# `sha256sum`, or `shasum -a 256` where there is none (macOS).
sha256() {
    if command -v sha256sum > /dev/null; then
        sha256sum "$@"
    elif command -v shasum > /dev/null; then
        shasum -a 256 "$@"
    else
        die "neither sha256sum nor shasum is installed"
    fi
}

# Whether the file $1 has the SHA-256 $2.
matches() {
    local sum
    sum="$(sha256 "$1")" || return 1
    [ "${sum%% *}" = "$2" ]
}

# Puts the pinned cargo-semver-checks under the tools directory and prints the path of its binary. The archive is
# downloaded unless a copy with the pinned SHA-256 is there already, checked against that number, and unpacked
# afresh beside the binary's place, then moved there in one step, as scripts/lint.sh does with its tools.
tool() {
    local tools machine entry target sum archive url dir part fresh said
    tools="${SEMVER_TOOLS:-target/tools}"
    # Asked here, not in `matches`: a `die` inside its command substitution would leave that subshell alone.
    command -v sha256sum > /dev/null || command -v shasum > /dev/null \
        || die "neither sha256sum nor shasum is installed"
    machine="$(uname -sm)"
    target=
    for entry in "${SEMVER_CHECKS_ARCHIVES[@]}"; do
        if [ "${entry%%|*}" = "$machine" ]; then
            entry="${entry#*|}"
            target="${entry%%|*}"
            sum="${entry#*|}"
        fi
    done
    [ -n "$target" ] \
        || die "no cargo-semver-checks is pinned for this machine ($machine): scripts/semver.sh runs on Linux and macOS, x86_64 and 64-bit Arm"
    archive="cargo-semver-checks-$target.tar.gz"
    url="https://github.com/obi1kenobi/cargo-semver-checks/releases/download/v$SEMVER_CHECKS_VERSION/$archive"
    dir="$tools/cargo-semver-checks-$SEMVER_CHECKS_VERSION"
    mkdir -p "$tools"
    if ! [ -f "$tools/$archive" ] || ! matches "$tools/$archive" "$sum"; then
        command -v curl > /dev/null || die "curl is not installed: it downloads $url"
        part="$(mktemp "$tools/$archive.XXXXXX")" || die "could not make a file beside $tools/$archive"
        if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$part" "$url"; then
            rm -f "$part"
            die "could not download $url"
        fi
        if ! matches "$part" "$sum"; then
            rm -f "$part"
            die "$url is not the cargo-semver-checks with SHA-256 $sum"
        fi
        mv -f "$part" "$tools/$archive"
    fi
    fresh="$(mktemp -d "$dir.XXXXXX")" || die "could not make a directory beside $dir"
    if ! tar -xzf "$tools/$archive" -C "$fresh"; then
        rm -rf "$fresh"
        die "could not unpack $tools/$archive"
    fi
    if ! [ -x "$fresh/cargo-semver-checks" ]; then
        rm -rf "$fresh"
        die "$tools/$archive holds no executable cargo-semver-checks"
    fi
    if ! said="$("$fresh/cargo-semver-checks" semver-checks --version 2>&1)"; then
        rm -rf "$fresh"
        die "cargo-semver-checks of $tools/$archive --version failed: $said"
    fi
    if [ "$said" != "cargo-semver-checks $SEMVER_CHECKS_VERSION" ]; then
        rm -rf "$fresh"
        die "cargo-semver-checks of $tools/$archive is not version $SEMVER_CHECKS_VERSION: $said"
    fi
    mkdir -p "$dir"
    if ! mv -f "$fresh/cargo-semver-checks" "$dir/cargo-semver-checks"; then
        rm -rf "$fresh"
        die "could not put cargo-semver-checks at $dir/cargo-semver-checks"
    fi
    rm -rf "$fresh"
    printf '%s\n' "$dir/cargo-semver-checks"
}

# The workspace's version: `version` of [workspace.package].
version() {
    local version
    version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
    if [ -z "$version" ] || [ "$(printf '%s\n' "$version" | wc -l | tr -d ' ')" != 1 ]; then
        die "expected one \`version = \"...\"\` line in Cargo.toml ([workspace.package])"
    fi
    printf '%s\n' "$version"
}

# Whether the section `[Unreleased]` of CHANGELOG.md declares a break of `persia`: an entry `- **Breaking** (...)`
# whose list of crates names `persia` (the changelog's convention; `persia-engine` alone is not `persia`).
declared() {
    [ -f CHANGELOG.md ] || die "CHANGELOG.md is not a file"
    awk '
        index($0, "## [Unreleased]") == 1 { on = 1; next }
        on && /^## \[/ { exit }
        on && /^- \*\*Breaking\*\* \([^)]*`persia`[^)]*\):/ { found = 1 }
        END { exit !found }
    ' CHANGELOG.md
}

# The lines of the snapshot $1 without its header, in the byte order `comm` reads. A header line starts with `# `; a
# line that starts with `#[non_exhaustive]` is an item.
body() {
    sed '/^# /d' "$1" | LC_ALL=C sort
}

# The entries of $ACCEPTED, each a line `- <line of the release>` and a line `+ <line that replaces it>`, in the file's
# order. A line that starts with `#`, and a blank one, is no entry. Stops on a line of another form, a `-` line without
# its `+` line on the next line or a `+` line without its `-` line, and a release line accepted twice.
accepted() {
    [ -f "$ACCEPTED" ] || die "$ACCEPTED is not a file"
    awk -v file="$ACCEPTED" '
        function fail(at, why) {
            printf "semver: %s:%d: %s\n", file, at, why > "/dev/stderr"
            bad = 1
            exit 1
        }
        /^#/ || /^[ \t]*$/ {
            if (minus != "") fail(at, "a `-` line not followed by the `+` line that replaces it")
            next
        }
        /^- ./ {
            if (minus != "") fail(at, "a `-` line not followed by the `+` line that replaces it")
            minus = substr($0, 3)
            at = FNR
            if (minus in seen) fail(at, "the release line `" minus "` is accepted twice")
            seen[minus] = 1
            next
        }
        /^\+ ./ {
            if (minus == "") fail(FNR, "a `+` line without the `-` line of the release it replaces")
            print "- " minus
            print
            minus = ""
            next
        }
        { fail(FNR, "not `# ...`, `- <line of the release>` or `+ <line that replaces it>`") }
        END {
            if (bad) exit 1
            if (minus != "") fail(at, "a `-` line not followed by the `+` line that replaces it")
        }
    ' "$ACCEPTED"
}

# The snapshot check of ROADMAP 10.5.29 (see the top of this file): compares $SNAPSHOT with the one in the package of
# the release $1 of `persia` on crates.io, whose SHA-256 the index gives as $2, in the empty directory $3, and lists
# what breaks a caller. Fails on a break unless $4 is `declared` (`[Unreleased]` declares a break of `persia`). $5 is
# the entries of $ACCEPTED (what `accepted` prints): their release lines are not counted as gone, and an entry the
# change does not need fails, declared or not.
snapshot() {
    local version="$1" cksum="$2" scratch="$3" state="$4" entries="$5" url status=0
    url="$CRATES/$PACKAGE/$PACKAGE-$version.crate"
    [ -f "$SNAPSHOT" ] || die "$SNAPSHOT is not a file"
    curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$scratch/package" "$url" || die "could not download $url"
    matches "$scratch/package" "$cksum" || die "$url is not the package with the SHA-256 $cksum that $INDEX lists"
    tar -xzf "$scratch/package" -C "$scratch" "$PACKAGE-$version/public-api.txt" 2> /dev/null \
        || die "$url holds no $PACKAGE-$version/public-api.txt to compare $SNAPSHOT with"
    body "$scratch/$PACKAGE-$version/public-api.txt" > "$scratch/released" || die "could not read the snapshot of $url"
    body "$SNAPSHOT" > "$scratch/here" || die "could not read $SNAPSHOT"
    # The lines of the release that are gone, and the lines this snapshot adds.
    LC_ALL=C comm -23 "$scratch/released" "$scratch/here" > "$scratch/gone" || die "could not compare the two snapshots"
    LC_ALL=C comm -13 "$scratch/released" "$scratch/here" > "$scratch/added" || die "could not compare the two snapshots"
    # The accepted entries (ROADMAP 10.5.32): one whose release line is gone and whose replacement is added is taken,
    # and its release line is no break; any other is stale.
    if [ -n "$entries" ]; then
        printf '%s\n' "$entries" > "$scratch/accepted" || die "could not write $scratch/accepted"
    else
        : > "$scratch/accepted" || die "could not write $scratch/accepted"
    fi
    awk -v taken="$scratch/taken" -v pairs="$scratch/pairs" -v stale="$scratch/stale" '
        FILENAME == ARGV[1] { gone[$0] = 1; next }
        FILENAME == ARGV[2] { added[$0] = 1; next }
        /^- / { minus = substr($0, 3); next }
        {
            plus = substr($0, 3)
            if ((minus in gone) && (plus in added)) {
                print minus > taken
                print "- " minus > pairs
                print "+ " plus > pairs
            } else {
                print "- " minus > stale
                print "+ " plus > stale
                if (!(minus in gone)) print "  (the change does not remove this line of the release)" > stale
                if (!(plus in added)) print "  (the change does not add this line)" > stale
            }
        }
    ' "$scratch/gone" "$scratch/added" "$scratch/accepted" || die "could not read $ACCEPTED's entries"
    touch "$scratch/taken" "$scratch/pairs" "$scratch/stale" || die "could not write to $scratch"
    # A line of the release that is gone and not accepted (`-`), and an added line (`+`) that a caller's code written
    # against the release no longer compiles with: a variant of an enum, or a field of a variant, that the release
    # lists without `#[non_exhaustive]` (`pub enum ...`, `pub variant ...`), which breaks a `match` or a constructor
    # that listed them all; and a field of a struct the release shows as buildable (ROADMAP 10.5.33), neither
    # `#[non_exhaustive]` nor marked `{ /* private fields */ }`, which breaks a struct literal or a pattern without
    # `..`. A unit struct counts as buildable; a tuple struct has no field lines (its fields are in its own line, so
    # an added one is a `-`). A variant or field the release has already is not added (a changed line of it is a
    # `-`). Variant and struct fields have no attributes of their own. An accepted entry that replaces the line of a
    # struct of the release with one that is marked or `#[non_exhaustive]` makes the struct unbuildable (a snapshot
    # older than the mark shows none); no entry makes a struct buildable.
    LC_ALL=C sort "$scratch/taken" | LC_ALL=C comm -23 "$scratch/gone" - | sed 's/^/- /' > "$scratch/breaks" \
        || die "could not compare the two snapshots"
    awk '
        # The path of the struct of the snapshot line `s`, or "" when it is no line of a struct without
        # `#[non_exhaustive]`; `buildable` is then whether it has no private fields.
        function struct_of(s) {
            if (index(s, "pub struct ") != 1) return ""
            buildable = !(length(s) > length(marker) && substr(s, length(s) - length(marker) + 1) == marker)
            s = substr(s, 12)
            sub(/[<( ].*/, "", s)
            return s
        }
        BEGIN { marker = " { /* private fields */ }" }
        FILENAME == ARGV[1] {
            if (index($0, "pub enum ") == 1) {
                path = substr($0, 10); sub(/<.*/, "", path); enums[path] = 1
            }
            path = struct_of($0)
            if (path != "" && buildable) structs[path] = 1
            if (index($0, "pub field ") == 1) {
                path = substr($0, 11); sub(/: .*/, "", path); members[path] = 1
            }
            line = $0
            sub(/^#\[non_exhaustive\] /, "", line)
            if (index(line, "pub variant field ") == 1) {
                path = substr(line, 19); sub(/: .*/, "", path); fields[path] = 1
            } else if (index(line, "pub variant ") == 1) {
                path = substr(line, 13); sub(/[ (].*/, "", path); known[path] = 1
                if (line == $0) variants[path] = 1
            }
            next
        }
        FILENAME == ARGV[2] {
            if (index($0, "- ") == 1) {
                was = struct_of(substr($0, 3))
                next
            }
            now = struct_of(substr($0, 3))
            # An entry only takes buildability away: the line of a release can overstate it (a snapshot older than
            # the mark), never understate it, so a struct the release shows with a private field stays unbuildable.
            if (was != "" && (now != was || !buildable)) delete structs[was]
            next
        }
        {
            line = $0
            sub(/^#\[non_exhaustive\] /, "", line)
            if (index(line, "pub field ") == 1) {
                path = substr(line, 11); sub(/: .*/, "", path)
                if (path in members) next
                sub(/::[^:]*$/, "", path)
                if (path in structs) print "+ " $0
            } else if (index(line, "pub variant field ") == 1) {
                path = substr(line, 19); sub(/: .*/, "", path)
                if (path in fields) next
                sub(/::[^:]*$/, "", path)
                if (path in variants) print "+ " $0
            } else if (index(line, "pub variant ") == 1) {
                path = substr(line, 13); sub(/[ (].*/, "", path)
                if (path in known) next
                sub(/::[^:]*$/, "", path)
                if (path in enums) print "+ " $0
            }
        }
    ' "$scratch/released" "$scratch/pairs" "$scratch/added" >> "$scratch/breaks" \
        || die "could not compare the two snapshots"
    if [ -s "$scratch/pairs" ]; then
        echo "semver: $ACCEPTED accepts these lines of the release, each replaced by the line after it:"
        sed 's/^/semver:   /' "$scratch/pairs"
    fi
    if [ -s "$scratch/stale" ]; then
        {
            echo "semver: $ACCEPTED has entries this change does not need (below): an entry is a line the change"
            echo "semver: removes from the release's snapshot and the line it adds in its place. Remove them"
            sed 's/^/semver:   /' "$scratch/stale"
        } >&2
        status=1
    fi
    if ! [ -s "$scratch/breaks" ]; then
        if [ -s "$scratch/pairs" ]; then
            echo "semver: $SNAPSHOT keeps every other line of the one of $PACKAGE $version on crates.io, and adds no"
            echo "semver: variant or field where that one shows neither #[non_exhaustive] nor private fields"
        else
            echo "semver: $SNAPSHOT keeps every line of the one of $PACKAGE $version on crates.io, and adds no variant"
            echo "semver: or field where that one shows neither #[non_exhaustive] nor private fields"
        fi
        return "$status"
    fi
    echo "semver: $SNAPSHOT against the one of $PACKAGE $version on crates.io: lines of the release that are gone or"
    echo "semver: changed (-), and variants or fields added where the release shows neither #[non_exhaustive] nor"
    echo "semver: private fields (+):"
    sed 's/^/semver:   /' "$scratch/breaks"
    if [ "$state" = declared ]; then
        echo "semver: [Unreleased] of CHANGELOG.md declares a break of $PACKAGE: they pass"
        return "$status"
    fi
    echo "semver: the public-API snapshot breaks $PACKAGE's API (above), and [Unreleased] of CHANGELOG.md declares no" \
        "break of $PACKAGE. A break needs an entry \`- **Breaking** (\`$PACKAGE\`): ...\` there, and the release that" \
        "ships it the version bump docs/stability.md requires. A change that breaks no caller (a renamed parameter, a" \
        "function made \`const\`, a new rendering) is accepted instead by an entry in $ACCEPTED" >&2
    return 1
}

# The scratch directory of `check`, removed when the script exits.
SCRATCH=
trap '[ -z "$SCRATCH" ] || rm -rf "$SCRATCH"' EXIT

check() {
    local semver_checks version entries index line cksum state failed
    # The list first: a malformed one stops the check before anything is downloaded or read from the network.
    entries="$(accepted)"
    semver_checks="$(tool)"
    version="$(version)"
    command -v curl > /dev/null || die "curl is not installed: it reads $INDEX"
    index="$(curl --proto '=https' --tlsv1.2 -fsSL --retry 3 "$INDEX")" || die "could not read $INDEX"
    # One JSON object a line, one line a version, with its `"vers"` and its `"yanked"` flag. Matched in the shell,
    # not with `grep -q`: a reader that leaves early would break the pipe of its writer (pipefail).
    case "$index" in
        *"\"name\":\"$PACKAGE\""*) ;;
        *) die "$INDEX does not list the crate $PACKAGE: $(printf '%s\n' "$index" | head -c 200)" ;;
    esac
    line="$(printf '%s\n' "$index" | grep -F "\"vers\":\"$version\"," || true)"
    set -- semver-checks -p "$PACKAGE" --default-features --features "$FEATURES"
    case "$line" in
        *'"yanked":false'*)
            cksum="$(printf '%s\n' "$line" | sed -n 's/.*"cksum":"\([0-9a-f]\{64\}\)".*/\1/p')"
            [ -n "$cksum" ] || die "$INDEX gives no SHA-256 (\`cksum\`) for the package of $PACKAGE $version"
            if declared; then
                state=declared
                echo "semver: $PACKAGE $version is released and [Unreleased] of CHANGELOG.md declares a break of"
                echo "semver: $PACKAGE: the change is checked as a major release of $version, which may break the API"
                set -- "$@" --baseline-version "$version" --release-type major
            else
                state=undeclared
                echo "semver: $PACKAGE $version is released and [Unreleased] of CHANGELOG.md declares no break of"
                echo "semver: $PACKAGE: the change is checked as a minor release of $version, which may add to the API"
                echo "semver: and may not break it"
                set -- "$@" --baseline-version "$version" --release-type minor
            fi
            # Both checks run, so one run reports what each finds; either fails the change.
            failed=
            SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/persia-semver.XXXXXX")" || die "could not make a scratch directory"
            snapshot "$version" "$cksum" "$SCRATCH" "$state" "$entries" || failed=1
            if ! "$semver_checks" "$@"; then
                echo "semver: cargo-semver-checks fails the change (above): it breaks $PACKAGE's API, and [Unreleased] of" \
                    "CHANGELOG.md declares no break of $PACKAGE. A break needs an entry \`- **Breaking** (\`$PACKAGE\`): ...\`" \
                    "there, and the release that ships it the version bump docs/stability.md requires" >&2
                failed=1
            fi
            [ -z "$failed" ] || exit 1
            ;;
        *)
            case "$line" in
                *'"yanked":true'*)
                    echo "semver: $PACKAGE $version is yanked on crates.io: cargo-semver-checks picks the release it compares"
                    ;;
                *)
                    echo "semver: $PACKAGE $version is not on crates.io: cargo-semver-checks picks the release it compares"
                    ;;
            esac
            echo "semver: with, and reads the bump from the two versions"
            echo "semver: $SNAPSHOT is compared with the one of a release only while the workspace's version is released"
            if declared; then
                echo "semver: [Unreleased] of CHANGELOG.md declares a break of $PACKAGE for the release after $version:"
                echo "semver: the change is checked as a major release"
                set -- "$@" --release-type major
            fi
            "$semver_checks" "$@" \
                || die "cargo-semver-checks fails the change (above): it breaks $PACKAGE's API without the version bump" \
                    "docs/stability.md requires"
            # The release PR empties the accepted list (ROADMAP 10.5.32): the release's snapshot has the lines its
            # entries accepted, so after the release they would be stale.
            [ -z "$entries" ] \
                || die "$ACCEPTED has entries, and $PACKAGE $version is not a release on crates.io: the release PR" \
                    "empties the list (docs/releasing.md, step 5), since the release's snapshot has the lines they accept"
            ;;
    esac
}

case "${1:-}" in
    "") check ;;
    tool) tool ;;
    *) die "usage: scripts/semver.sh [tool]" ;;
esac
