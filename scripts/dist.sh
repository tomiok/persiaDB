#!/usr/bin/env bash
# The release archives of the prebuilt binaries (ROADMAP 10.5.3): `persia` (the persia-cli crate) and `persia-server`,
# one archive per binary and target, named `<binary>-v<version>-<target>.tar.gz` (`.zip` on Windows), each holding one
# directory of that name with the binary, LICENSE and NOTICE. .github/workflows/release.yml runs this file on a runner
# of each target, and `just dist` runs it here. It publishes nothing: the archives are files under target/dist/.
#
#   scripts/dist.sh version             print the release's version: the workspace's; on a tag, the tag must be `v` + it
#   scripts/dist.sh names               print the name of every archive of the release, one per line
#   scripts/dist.sh package [<target>]  build both binaries for <target> (this machine's target, the default, and no
#                                       other) with the pinned toolchain, archive each, then run each from its archive
#                                       and compare its `--version` line with the version
#   scripts/dist.sh verify [<dir>]      <dir> (default target/dist, relative to the repository) holds the archives
#                                       `names` prints and nothing else, and each holds one directory with its
#                                       target's binary, LICENSE and NOTICE and nothing else
#
# A script, not a `cargo xtask` command (ADR-0003 keeps repo tooling in xtask; ADR-0076's amendment records this
# exception): the archives are written by tar and 7z either way, and a release runner then builds nothing but the two
# binaries. `cargo test -p xtask` (xtask/src/repo_checks/dist.rs) holds TARGETS and BINS to the release workflow's
# matrix and to the binaries the two crates build, and runs `version`, `names` and the failures of `verify`. Written
# for bash 3.2 (macOS) and the tools every runner has: tar, and 7z on Windows; `verify` runs on Linux and also needs
# unzip, cmp and file.
set -euo pipefail

# The targets a release is built for, each on a runner of that target (the build matrix of release.yml).
TARGETS=(
    x86_64-unknown-linux-gnu
    aarch64-unknown-linux-gnu
    x86_64-apple-darwin
    aarch64-apple-darwin
    x86_64-pc-windows-msvc
)
# `<binary>:<package>`: the binary an archive holds and the crate that builds it.
BINS=(
    persia:persia-cli
    persia-server:persia-server
)

cd "$(dirname "$0")/.."

die() {
    echo "dist: $*" >&2
    exit 1
}

# The workspace's version. A release is built from the tag `v<version>`: on a tag (GitHub sets GITHUB_REF_TYPE and
# GITHUB_REF_NAME) any other name fails here, before anything is built. Without a tag this is a dry run.
version() {
    local version
    version="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)"
    if [ -z "$version" ] || [ "$(printf '%s\n' "$version" | wc -l | tr -d ' ')" != 1 ]; then
        die "expected one \`version = \"...\"\` line in Cargo.toml ([workspace.package])"
    fi
    if [ "${GITHUB_REF_TYPE:-}" = tag ] && [ "${GITHUB_REF_NAME:-}" != "v$version" ]; then
        die "the tag ${GITHUB_REF_NAME:-} is not v$version, the workspace's version (docs/releasing.md)"
    fi
    printf '%s\n' "$version"
}

# `.exe` for a Windows target, nothing otherwise.
exe_suffix() {
    case "$1" in
        *-windows-*) echo .exe ;;
        *) echo ;;
    esac
}

# The archive format of a target, as its file extension.
archive_suffix() {
    case "$1" in
        *-windows-*) echo .zip ;;
        *) echo .tar.gz ;;
    esac
}

names() {
    local version target entry
    version="$(version)"
    for target in "${TARGETS[@]}"; do
        for entry in "${BINS[@]}"; do
            echo "${entry%%:*}-v$version-$target$(archive_suffix "$target")"
        done
    done
}

package() {
    local version pin rustc_vv host target out dir suffix entry bin package exe printed stem archive glibc
    version="$(version)"
    # The pinned toolchain (rust-toolchain.toml), which rustup selects in this directory: a release is built with
    # no other, so an override (`RUSTUP_TOOLCHAIN`, `cargo +x`) or a rustc that is not rustup's fails here.
    pin="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
    rustc_vv="$(rustc -vV | tr -d '\r')"
    [ -n "$pin" ] || die "expected one \`channel = \"...\"\` line in rust-toolchain.toml"
    [ "$(printf '%s\n' "$rustc_vv" | sed -n 's/^release: //p')" = "$pin" ] \
        || die "rustc is not the pinned toolchain $pin (rust-toolchain.toml): $(printf '%s\n' "$rustc_vv" | sed -n 1p)"
    host="$(printf '%s\n' "$rustc_vv" | sed -n 's/^host: //p')"
    target="${1:-$host}"
    case " ${TARGETS[*]} " in
        *" $target "*) ;;
        *) die "no release archive is built for $target (one of: ${TARGETS[*]})" ;;
    esac
    # Each binary is run below, so it is built where it runs: no cross-compilation.
    [ "$target" = "$host" ] || die "$target is not this machine's target ($host)"
    echo "dist: v$version for $target with $(printf '%s\n' "$rustc_vv" | sed -n 1p)"
    out="${DIST_DIR:-target/dist}"
    dir="${CARGO_TARGET_DIR:-target}/$target/release"
    suffix="$(exe_suffix "$target")"
    mkdir -p "$out"
    for entry in "${BINS[@]}"; do
        bin="${entry%%:*}"
        package="${entry#*:}"
        # One package per build, as `cargo install` builds it: two packages in one build would share the features
        # either turns on in a common dependency (persia-cli's `persia/internal`).
        cargo build --release --locked --target "$target" -p "$package" --bin "$bin"
        exe="$dir/$bin$suffix"
        stem="$bin-v$version-$target"
        archive="$stem$(archive_suffix "$target")"
        rm -rf "${out:?}/$stem" "${out:?}/$stem.check" "${out:?}/$archive"
        mkdir "$out/$stem" "$out/$stem.check"
        cp "$exe" LICENSE NOTICE "$out/$stem/"
        # Relative paths only: Git Bash on Windows rewrites an argument that looks like an absolute POSIX path.
        case "$target" in
            *-windows-*)
                (cd "$out" && 7z a -tzip -bd "$archive" "$stem" > /dev/null)
                (cd "$out/$stem.check" && 7z x -bd "../$archive" > /dev/null)
                ;;
            *)
                # macOS's tar would add an `._<name>` entry for a file with extended attributes (COPYFILE_DISABLE)
                # and pax headers for the attributes themselves (`--no-xattrs`), which GNU tar warns about on
                # every unpack. GNU tar takes the option too and stores none anyway.
                (cd "$out" && COPYFILE_DISABLE=1 tar --no-xattrs -czf "$archive" "$stem")
                (cd "$out/$stem.check" && tar -xzf "../$archive")
                ;;
        esac
        # The binary as a user gets it, unpacked from its archive and run on this machine: its `--version` line is
        # `<binary> <version>` (clap's for `persia`; persia-server prints the same form).
        printed="$("$out/$stem.check/$stem/$bin$suffix" --version | tr -d '\r')" \
            || die "$archive: $bin --version failed"
        [ "$printed" = "$bin $version" ] || die "$archive: $bin --version printed '$printed', not '$bin $version'"
        # The archive is the result. Windows can hold a file that has just run for a moment: what is left of the
        # two directories is not an archive, and the next run removes it first.
        rm -rf "${out:?}/$stem" "${out:?}/$stem.check" \
            || echo "dist: could not remove $out/$stem or $out/$stem.check" >&2
        echo "dist: $out/$archive holds '$printed'"
        case "$target" in
            *-linux-gnu)
                # The newest glibc symbol version the binary asks for: the oldest glibc it starts on.
                if command -v objdump > /dev/null; then
                    glibc="$(objdump -T "$exe" | { grep -o 'GLIBC_[0-9.]*' || true; } | LC_ALL=C sort -u -V | tail -n 1)"
                    echo "dist: $bin for $target needs glibc ${glibc#GLIBC_} or newer"
                fi
                ;;
        esac
    done
}

# A part of what `file -b` says of an executable of each target.
file_pattern() {
    case "$1" in
        x86_64-unknown-linux-gnu) echo '*ELF 64-bit*x86-64*' ;;
        aarch64-unknown-linux-gnu) echo '*ELF 64-bit*aarch64*' ;;
        x86_64-apple-darwin) echo '*Mach-O 64-bit*x86_64*' ;;
        aarch64-apple-darwin) echo '*Mach-O 64-bit*arm64*' ;;
        x86_64-pc-windows-msvc) echo '*PE32+*x86-64*' ;;
        *) die "no file pattern for $1" ;;
    esac
}

verify() {
    local version dir target entry bin stem archive members want kind pattern
    version="$(version)"
    dir="${1:-${DIST_DIR:-target/dist}}"
    [ -d "$dir" ] || die "$dir is not a directory"
    want="$(names | LC_ALL=C sort)"
    members="$(ls -A "$dir" | LC_ALL=C sort)"
    if [ "$members" != "$want" ]; then
        die "$dir does not hold exactly the archives of v$version. It holds:
$members
Expected:
$want"
    fi
    # Not `local`: the EXIT trap reads it after this function has returned.
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for target in "${TARGETS[@]}"; do
        for entry in "${BINS[@]}"; do
            bin="${entry%%:*}$(exe_suffix "$target")"
            stem="${entry%%:*}-v$version-$target"
            archive="$dir/$stem$(archive_suffix "$target")"
            # The files the archive holds, without its directory entries: one directory named like the archive
            # with the binary, LICENSE and NOTICE. With what the tool warns of: a warning (an extended header GNU
            # tar does not know, say) is then a line that is not one of the three.
            case "$archive" in
                *.zip) members="$(unzip -Z1 "$archive" 2>&1)" || die "$archive: unzip cannot list it: $members" ;;
                *) members="$(tar -tzf "$archive" 2>&1)" || die "$archive: tar cannot list it: $members" ;;
            esac
            members="$(printf '%s\n' "$members" | tr -d '\r' | { grep -v '/$' || true; } | LC_ALL=C sort)"
            want="$(printf '%s\n' "$stem/$bin" "$stem/LICENSE" "$stem/NOTICE" | LC_ALL=C sort)"
            if [ "$members" != "$want" ]; then
                die "$archive holds:
$members
Expected:
$want"
            fi
            case "$archive" in
                *.zip) unzip -q "$archive" -d "$scratch" ;;
                *) tar -xzf "$archive" -C "$scratch" ;;
            esac
            cmp -s LICENSE "$scratch/$stem/LICENSE" || die "$archive: LICENSE is not the repository's"
            cmp -s NOTICE "$scratch/$stem/NOTICE" || die "$archive: NOTICE is not the repository's"
            # The binary is an executable of the archive's target (`package` ran it on a machine of that target).
            kind="$(file -b "$scratch/$stem/$bin")"
            pattern="$(file_pattern "$target")"
            # shellcheck disable=SC2254 # the pattern is a glob
            case "$kind" in
                $pattern) ;;
                *) die "$archive: $bin is not an executable of $target: $kind" ;;
            esac
            case "$archive" in
                *.tar.gz) [ -x "$scratch/$stem/$bin" ] || die "$archive: $bin has no execute permission" ;;
            esac
            echo "dist: ok $archive"
        done
    done
    echo "dist: the archives of v$version are complete: $(names | wc -l | tr -d ' ') of them"
}

case "${1:-}" in
    version) version ;;
    names) names ;;
    package) package "${2:-}" ;;
    verify) verify "${2:-}" ;;
    *) die "usage: scripts/dist.sh version | names | package [<target>] | verify [<dir>]" ;;
esac
