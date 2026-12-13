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
#                                       target's binary, LICENSE and NOTICE and nothing else; a Linux binary needs
#                                       no glibc newer than the floor, a Windows one imports only the DLLs listed
#   scripts/dist.sh glibc               read `objdump -T <binary>` on stdin, print the newest glibc version the
#                                       binary needs, and fail when it is newer than the floor (GLIBC_FLOOR below)
#   scripts/dist.sh imports             read `objdump -p <binary>` on stdin, print the DLLs a Windows binary imports,
#                                       and fail on one that is not in WINDOWS_DLLS below, or on a delay-loaded one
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
# The oldest glibc a Linux archive's binary may need (ROADMAP 10.5.15; docs/releasing.md states this number). The
# release workflow builds the Linux targets in a container whose glibc is this one, so a build reaches it, and
# `package` and `verify` fail on a binary that needs a newer one. Dotted digits only.
GLIBC_FLOOR=2.28
# The Windows binaries link the C runtime statically (ROADMAP 10.5.16): they need no Visual C++ Redistributable, and
# the runner's compiler can change without a user noticing. `package` passes these flags to rustc for a Windows
# target, and the zstd C library follows them (the cc crate compiles with /MT when the target has `crt-static`).
WINDOWS_RUSTFLAGS='-C target-feature=+crt-static'
# The DLLs a Windows binary may then import, in lower case: parts of Windows itself, and no C runtime
# (vcruntime140.dll, msvcp140.dll, api-ms-win-crt-*.dll, ucrtbase.dll). `package` and `verify` fail on any other, so
# a binary that starts to need one is a decision, written here and in docs/releasing.md.
WINDOWS_DLLS=(
    kernel32.dll
    ntdll.dll
    bcryptprimitives.dll
    api-ms-win-core-synch-l1-2-0.dll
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

# Whether the dotted version $1 is newer than $2, compared number by number: 2.34 is newer than 2.4.
newer() {
    local i a b x y
    local IFS=.
    # shellcheck disable=SC2206 # split on the dots
    x=($1) y=($2)
    for ((i = 0; i < ${#x[@]} || i < ${#y[@]}; i++)); do
        a="${x[i]:-0}"
        b="${y[i]:-0}"
        if ((10#$a > 10#$b)); then return 0; fi
        if ((10#$a < 10#$b)); then return 1; fi
    done
    return 1
}

# Reads the dynamic symbol table of a Linux binary (`objdump -T <binary>`) on stdin, prints the newest glibc version
# one of its symbols asks for, which is the oldest glibc the binary starts on, and fails when that is newer than
# GLIBC_FLOOR. Every reference counts, a weak one too: built against glibc 2.31 and run on 2.28, a binary whose only
# newer reference was a weak `gettid@GLIBC_2.30` did not start (measured for ROADMAP 10.5.15). A table that names no
# glibc version fails as well: it is not the table of a binary linked against glibc, or objdump printed something else.
glibc() {
    local what="${1:-the binary}" version needed=
    [[ "$GLIBC_FLOOR" =~ ^[0-9]+(\.[0-9]+)+$ ]] || die "GLIBC_FLOOR is '$GLIBC_FLOOR', not a version"
    while IFS= read -r version; do
        version="${version#GLIBC_}"
        if [ -z "$needed" ] || newer "$version" "$needed"; then
            needed="$version"
        fi
    done < <(grep -E -o 'GLIBC_[0-9]+(\.[0-9]+)+' || true)
    [ -n "$needed" ] || die "$what: no GLIBC_ version in the symbol table on stdin (\`objdump -T <binary>\`)"
    if newer "$needed" "$GLIBC_FLOOR"; then
        die "$what needs glibc $needed, newer than the declared floor $GLIBC_FLOOR (docs/releasing.md)"
    fi
    printf '%s\n' "$needed"
}

# The symbol table `glibc` reads. No objdump is a failure: the floor is checked, never skipped.
symbols() {
    command -v objdump > /dev/null || die "objdump (binutils) is not installed: it reads the glibc a Linux binary needs"
    objdump -T "$1" || die "objdump cannot read the dynamic symbols of $1"
}

# Reads the headers of a Windows binary (`objdump -p <binary>`, GNU or LLVM) on stdin, prints the DLLs it imports,
# in lower case and sorted, and fails when one is not in WINDOWS_DLLS, when the binary delay-loads a DLL (the import
# table does not name those), or when the text names no DLL at all: every Windows program imports one, so that is
# not the output of objdump for a Windows binary.
imports() {
    local what="${1:-the binary}" text names delay name allowed found refused=
    text="$(tr -d '\r')"
    names="$(printf '%s\n' "$text" | sed -n 's/^[[:space:]]*DLL Name: //p' | tr '[:upper:]' '[:lower:]' | LC_ALL=C sort -u)"
    [ -n "$names" ] || die "$what: no \`DLL Name:\` line in the headers on stdin (\`objdump -p <binary>\`)"
    delay="$(printf '%s\n' "$text" | sed -n 's/^Entry d \([0-9a-f]*\) \([0-9a-f]*\) Delay Import Directory.*$/\1\2/p')"
    [ -n "$delay" ] || die "$what: no \`Delay Import Directory\` line in the headers on stdin (\`objdump -p <binary>\`)"
    case "$delay" in
        *[!0]*) die "$what delay-loads a DLL, which its import table does not name (docs/releasing.md)" ;;
    esac
    for name in $names; do
        found=
        for allowed in "${WINDOWS_DLLS[@]}"; do
            if [ "$name" = "$allowed" ]; then found=1; fi
        done
        if [ -z "$found" ]; then refused="$refused $name"; fi
    done
    if [ -n "$refused" ]; then
        die "$what imports$refused: not a DLL a release binary may import (docs/releasing.md; WINDOWS_DLLS)"
    fi
    printf '%s\n' "$names"
}

# The headers `imports` reads, from the first of GNU objdump and llvm-objdump this machine has. Neither is a failure:
# the imports are checked, never skipped.
headers() {
    local tool
    for tool in objdump llvm-objdump; do
        if command -v "$tool" > /dev/null; then
            "$tool" -p "$1" || die "$tool cannot read the headers of $1"
            return
        fi
    done
    die "neither objdump nor llvm-objdump is installed: one reads the DLLs a Windows binary imports"
}

package() {
    local version pin rustc_vv host target out dir suffix entry bin package exe printed stem archive glibc flags dlls
    version="$(version)"
    # A release is built with the rustc flags this script sets and no others. Cargo takes them from the first of
    # these variables that is set, before any configuration file, so one from the caller would replace the flags
    # below, or change a build that sets none, without a word.
    flags="$(env | { grep -E -o '^(CARGO_ENCODED_RUSTFLAGS|RUSTFLAGS|CARGO_BUILD_RUSTFLAGS|CARGO_TARGET_[A-Za-z0-9_]+_RUSTFLAGS)=' || true; })"
    if [ -n "$flags" ]; then
        die "$(printf '%s' "$flags" | tr '\n' ' ' | tr -d '=') is set: a release is built with the rustc flags of scripts/dist.sh alone"
    fi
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
    case "$target" in
        *-windows-msvc)
            # `target.<triple>.rustflags`, as an environment variable: the flags reach the target's crates and not
            # the build scripts, and nothing was set above them (checked at the start).
            flags="CARGO_TARGET_$(printf '%s' "$target" | tr '[:lower:]-' '[:upper:]_')_RUSTFLAGS"
            export "$flags=$WINDOWS_RUSTFLAGS"
            echo "dist: $flags=$WINDOWS_RUSTFLAGS"
            ;;
    esac
    for entry in "${BINS[@]}"; do
        bin="${entry%%:*}"
        package="${entry#*:}"
        # One package per build, as `cargo install` builds it: two packages in one build would share the features
        # either turns on in a common dependency (persia-cli's `persia/internal`).
        cargo build --release --locked --target "$target" -p "$package" --bin "$bin"
        exe="$dir/$bin$suffix"
        case "$target" in
            *-linux-gnu)
                # The oldest glibc the binary starts on, held to the declared floor before anything is archived.
                glibc="$(symbols "$exe" | glibc "$bin for $target")"
                echo "dist: $bin for $target needs glibc $glibc or newer (the floor is $GLIBC_FLOOR)"
                ;;
            *-windows-msvc)
                # The DLLs the binary imports, held to the list before anything is archived.
                dlls="$(headers "$exe" | imports "$bin for $target")"
                echo "dist: $bin for $target imports $(printf '%s' "$dlls" | tr '\n' ' ')"
                ;;
        esac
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
    local version dir target entry bin stem archive members want kind pattern glibc dlls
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
            case "$target" in
                *-linux-gnu)
                    # Checked again on the binary as it is packaged, for both architectures: objdump reads the
                    # symbol table of either.
                    glibc="$(symbols "$scratch/$stem/$bin" | glibc "$archive: $bin")"
                    echo "dist: $archive: $bin needs glibc $glibc or newer (the floor is $GLIBC_FLOOR)"
                    ;;
                *-windows-msvc)
                    # And the imports of a Windows binary as it is packaged: this machine's objdump reads them.
                    dlls="$(headers "$scratch/$stem/$bin" | imports "$archive: $bin")"
                    echo "dist: $archive: $bin imports $(printf '%s' "$dlls" | tr '\n' ' ')"
                    ;;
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
    glibc) glibc ;;
    imports) imports ;;
    *) die "usage: scripts/dist.sh version | names | package [<target>] | verify [<dir>] | glibc | imports" ;;
esac
