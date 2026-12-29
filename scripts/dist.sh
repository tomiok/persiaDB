#!/usr/bin/env bash
# The release archives of the prebuilt binaries (ROADMAP 10.5.3): `persia` (the persia-cli crate) and `persia-server`,
# one archive per binary and target, named `<binary>-v<version>-<target>.tar.gz` (`.zip` on Windows), each holding one
# directory of that name with the binary, LICENSE and NOTICE; and what a release adds to them (ROADMAP 10.5.4): the
# checksum file SHA256SUMS and a keyless Sigstore signature of it and of each archive. .github/workflows/release.yml
# runs this file, the build on a runner of each target, and `just dist` runs `package` here. Only `publish` on a
# version tag publishes: everything else writes files under target/dist/.
#
#   scripts/dist.sh version             print the release's version: the workspace's; on a tag, the tag must be `v` + it
#   scripts/dist.sh names               print the name of every archive of the release, one per line
#   scripts/dist.sh assets              print the name of every file of the release: the archives, SHA256SUMS, and
#                                       `<file>.sigstore.json` for each of those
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
#   scripts/dist.sh bare-windows [<dir>]
#                                       on Windows: unpack the two Windows archives of <dir>, start both binaries in a
#                                       Windows container that has no Visual C++ runtime, and require of a program
#                                       built there with the default, dynamic runtime that it does not start in it
#   scripts/dist.sh bare-report         read what that container printed on stdin, and fail unless it found no
#                                       runtime DLL, each binary printed its version line, and the program that
#                                       needs the runtime failed for a DLL that is not there
#   scripts/dist.sh macos-install [<source>]
#                                       on macOS: fetch this Mac's two archives with curl from <source> (a directory,
#                                       the default target/dist, or the https:// address of a Release's files) and
#                                       run the install paths of docs/releasing.md: curl and tar, and a download
#                                       a browser marked, before and after the mark is taken off
#   scripts/dist.sh checksums [<dir>]   write <dir>/SHA256SUMS for the ten archives <dir> holds
#   scripts/dist.sh verify-checksums [<dir>]
#                                       <dir> holds the archives and SHA256SUMS, they match, and a copy of each
#                                       archive with one byte changed does not
#   scripts/dist.sh signing             print `true` or `false`: whether this run of the workflow signs (a pushed tag,
#                                       a manual run on a branch, or a pull request of this repository that changes
#                                       the workflow or this file, read as a list of changed files on stdin); a
#                                       manual run on a tag fails
#   scripts/dist.sh identity            print the identity a signature of this run carries: the release workflow of the
#                                       repository at `refs/tags/v<version>` on a tag, at the run's ref in a dry run
#   scripts/dist.sh cosign-install <dir>
#                                       download the pinned cosign into <dir> and check its SHA-256 (Linux x86_64)
#   scripts/dist.sh sign [<dir>]        sign SHA256SUMS and each archive with cosign: `<file>.sigstore.json` beside
#                                       each. Only in the workflow's sign job, which has the identity token
#   scripts/dist.sh verify-release [<dir>]
#                                       <dir> holds the files `assets` prints, the checksums match, each signature
#                                       verifies with the command docs/releasing.md gives, and a copy of each archive
#                                       with one byte changed fails both
#   scripts/dist.sh notes [<changelog>] print the release notes: the version's section of CHANGELOG.md
#   scripts/dist.sh publish [<dir>] [<changelog>]
#                                       on the version's tag, unless it has a Release or a draft already: create a
#                                       draft GitHub Release with the files of <dir> and the notes of <changelog>,
#                                       download the files again, check them as `verify-release` does, and publish
#                                       it. Without a tag: print what it would run
#
# A script, not a `cargo xtask` command (ADR-0003 keeps repo tooling in xtask; ADR-0076's amendment records this
# exception): the archives are written by tar and 7z either way, and a release runner then builds nothing but the two
# binaries. `cargo test -p xtask` (xtask/src/repo_checks/dist.rs) holds TARGETS and BINS to the release workflow's
# matrix and to the binaries the two crates build, and runs the commands that need no build, no signing tool and no
# network: `version`, `names`, `assets`, `glibc`, `imports`, `bare-report`, `checksums`, `verify-checksums`, `signing`,
# `notes`, the refusals of `package`, `verify`, `bare-windows`, `macos-install`, `sign`, `verify-release` and
# `publish`, the last three with stand-ins for cosign and gh, and `macos-install` itself where the tests run on a Mac.
# Written for bash 3.2 (macOS) and the tools every runner has: tar, and 7z and an objdump on Windows. `bare-windows`
# needs Docker and rustc on Windows, and `macos-install` curl, xattr and uuidgen, which macOS has. `verify`, the
# checksum and signature commands and `publish` run on Linux (`checksums`, `verify-checksums` and `notes` on macOS
# too) and need unzip, cmp, file, objdump and sha256sum or shasum; `sign` and `verify-release` need cosign, and
# `publish` gh.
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
# ws2_32.dll is Windows Sockets: persia-server listens on TCP (ROADMAP 13.0.4). bcrypt.dll and advapi32.dll are the
# system's random source, which the server's TLS library reads through ring (ROADMAP 13.0.11). The list is shared by
# both binaries.
WINDOWS_DLLS=(
    kernel32.dll
    ntdll.dll
    bcryptprimitives.dll
    api-ms-win-core-synch-l1-2-0.dll
    ws2_32.dll
    bcrypt.dll
    advapi32.dll
)
# A Windows without the Visual C++ runtime (ROADMAP 10.5.22): Microsoft's Nano Server base image of Windows Server
# 2025, the release runner's Windows, by digest. It has no `vcruntime140*.dll` and no `msvcp140*.dll` (the runner has
# them in System32 and in five more directories of its PATH), and `bare-windows` looks before it runs anything.
# The digest is the image index of the tag in the comment; a newer one of the same Windows is a new digest.
WINDOWS_BARE_IMAGE=mcr.microsoft.com/windows/nanoserver@sha256:f29bdbc2a50e7c954c5514c24f94016446cf161906444cc007a1e0973ceb8065 # ltsc2025, 10.0.26100.34034
# What Windows answers for a program that needs a DLL it cannot find (STATUS_DLL_NOT_FOUND, 0xC0000135), as cmd's
# `%ERRORLEVEL%` prints it. Git Bash would show 127 for it, as for any failure of that kind.
DLL_NOT_FOUND=-1073741515
# The mark macOS puts on a file a browser downloaded (ROADMAP 10.5.17): Gatekeeper refuses a binary that carries it
# unless the binary is signed with a Developer ID and notarized, which a release's are not. docs/releasing.md names
# the attribute in the commands that take it off.
QUARANTINE=com.apple.quarantine
# The checksum file of a release and the suffix of a signature (ROADMAP 10.5.4): SHA256SUMS lists the ten archives,
# and it and each archive have a Sigstore bundle `<file>.sigstore.json` beside them, made by `cosign sign-blob` with
# the identity GitHub gives the release workflow's run (keyless: there is no key, and no secret in the repository).
SUMS=SHA256SUMS
BUNDLE=.sigstore.json
# Who issues that identity, and the cosign the workflow signs and verifies with: `cosign-linux-amd64` of this version
# with this SHA-256 (cosign_checksums.txt of its release), which `cosign-install` downloads and checks.
ISSUER=https://token.actions.githubusercontent.com
COSIGN_VERSION=3.1.6
COSIGN_SHA256=318a99ade4156a0c4113aa983b46c0a0830fa7896a096c63121ee47b610a94c6
# Where `notes` cuts release notes, in bytes: before the first entry or heading that starts past NOTES_LIMIT, and
# in any case before the line that would pass NOTES_MAX, so that what it prints, with its last line, stays under the
# 125 000 characters GitHub takes.
NOTES_LIMIT=100000
NOTES_MAX=120000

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

# The lines of the report $1 that follow a line `[$2]`, up to and with the next line that starts with `[`. A report
# has one such section; of a report with more, the lines of each are given, so it is not what `bare_report` expects
# and fails there. awk reads to the end on purpose, as in `notes`: one that left at the section's end would break
# the pipe under a long report, and `pipefail` would end the script there without a word.
part() {
    printf '%s\n' "$1" | awk -v name="[$2]" '
        on && /^\[/ { print; on = 0; next }
        on { print }
        $0 == name { on = 1 }
    '
}

# Waits until Docker's engine answers, about two minutes at most, and asks Windows for its service while it does
# not. On some runners of the image the service (`docker`, `AUTO_START`) is stopped when a job reaches this step,
# having ended with an error (`sc query`: STOPPED, exit 1066, service exit 1): seen in three rehearsals of
# `bare-windows`, up to 40 s into the job, and one of them failed at the pull. Why was not established.
# `net start docker` brought the engine up within seconds where it was tried; it fails when the service runs or is
# starting already, which is fine.
docker_engine() {
    local tries=0 said
    until said="$(docker version --format '{{.Server.Version}}' 2>&1)"; do
        [ "$tries" -lt 24 ] || die "the Docker engine does not answer after about two minutes: $said"
        [ "$tries" -gt 0 ] || echo "dist: the Docker engine does not answer: asking Windows for its service, and waiting"
        net start docker > /dev/null 2>&1 || true
        tries=$((tries + 1))
        sleep 5
    done
}

# Reads on stdin what the container of `bare-windows` printed, and fails unless it shows a start without the Visual
# C++ runtime: the search for the runtime's DLLs found none, each binary printed its `--version` line and ended with
# 0, and the control, a program that needs `vcruntime140.dll`, ended with DLL_NOT_FOUND and printed nothing. The
# control is what makes the run evidence: the release binaries import no runtime DLL, so they would start beside
# one too, and a Windows on which the control starts has the runtime somewhere the search did not look. The report
# is sections, each a line `[<name>]` and what the command printed: `[runtime]` to `[end]`, then `[<binary>.exe]`
# and `[control.exe]`, each to its `[exit] <code>`, then `[done]`.
bare_report() {
    local version text entry bin got
    version="$(version)"
    text="$(tr -d '\r')"
    [ "$(printf '%s\n' "$text" | sed -n '$p')" = "[done]" ] \
        || die "the report on stdin does not end with \`[done]\`: the container did not run to its end"
    got="$(part "$text" runtime)"
    [ -n "$got" ] || die "the report has no \`[runtime]\` section: nothing looked for the Visual C++ runtime"
    if [ "$got" != "[end]" ]; then
        die "this Windows has the Visual C++ runtime, so a start on it shows nothing (docs/releasing.md):
$got"
    fi
    for entry in "${BINS[@]}"; do
        bin="${entry%%:*}"
        got="$(part "$text" "$bin.exe")"
        if [ "$got" != "$bin $version
[exit] 0" ]; then
            die "$bin.exe did not print '$bin $version' and end with 0 on a Windows without the Visual C++ runtime:
$got"
        fi
    done
    got="$(part "$text" control.exe)"
    if [ "$got" != "[exit] $DLL_NOT_FOUND" ]; then
        die "the control, a program that needs vcruntime140.dll, did not fail for a missing DLL ($DLL_NOT_FOUND): this Windows would start a binary that needs the runtime, so the run shows nothing:
$got"
    fi
    echo "dist: no Visual C++ runtime DLL in the container; the $(printf '%s\n' "${BINS[@]}" | wc -l | tr -d ' ') binaries printed their version; a program that needs vcruntime140.dll did not start ($DLL_NOT_FOUND)"
}

# Starts the Windows binaries where no Visual C++ runtime is (ROADMAP 10.5.22). The runner that builds them has the
# redistributable, so their `--version` run in `package` shows nothing about a machine without it. Here the two
# archives of <dir> are unpacked and each binary is run in a container of WINDOWS_BARE_IMAGE, with a control beside
# them: a one-line program built by this machine's rustc with Rust's default, the dynamic runtime. The control must
# import `vcruntime140.dll` and start on the runner, and must not start in the container. `bare-report` reads what
# the container printed. Windows only: a Windows container runs on a Windows host (the release's Windows runner has
# Docker, with process isolation).
bare_windows() {
    local version dir target entry bin stem work mount needs said report
    version="$(version)"
    dir="${1:-${DIST_DIR:-target/dist}}"
    target=x86_64-pc-windows-msvc
    case "$(uname -s)" in
        MINGW* | MSYS*) ;;
        *) die "bare-windows runs a Windows container, which needs Windows and Docker: this is $(uname -s)" ;;
    esac
    command -v docker > /dev/null || die "docker is not installed: it runs the Windows without the Visual C++ runtime"
    [ -d "$dir" ] || die "$dir is not a directory"
    work="$dir/bare-windows.check"
    rm -rf "${work:?}"
    mkdir "$work"
    for entry in "${BINS[@]}"; do
        stem="${entry%%:*}-v$version-$target"
        [ -f "$dir/$stem.zip" ] || die "$dir/$stem.zip is not there (scripts/dist.sh package)"
        # Relative paths only, as in `package`.
        (cd "$work" && 7z x -bd "../$stem.zip" > /dev/null) || die "7z cannot unpack $dir/$stem.zip"
    done
    # The control: std's `println!` is enough to need the runtime, and no flag is given, so the runtime is dynamic.
    printf '%s\n' 'fn main() {' '    println!("control");' '}' > "$work/control.rs"
    (cd "$work" && rustc -o control.exe control.rs) || die "rustc cannot build the control"
    needs="$(headers "$work/control.exe" | tr -d '\r' | grep -i -c 'DLL Name: vcruntime140\.dll' || true)"
    [ "$needs" = 1 ] || die "the control does not import vcruntime140.dll: it would start anywhere, and shows nothing"
    said="$("$work/control.exe" | tr -d '\r')" || die "the control does not start on this machine, which has the runtime"
    [ "$said" = control ] || die "the control printed '$said' on this machine, not 'control'"
    # What the container runs: cmd's own commands and the three programs, nothing the image may lack. `dir /a /s /b`
    # prints the path of every file of the drive with such a name, hidden and system files included (`/a`), in the
    # directories the container's user may list, and nothing for none; the directory of the binaries is on the same
    # drive and holds no DLL.
    {
        printf '%s\r\n' '@echo off' 'echo [runtime]' \
            'dir /a /s /b C:\vcruntime140*.dll C:\msvcp140*.dll 2>nul' 'echo [end]'
        for entry in "${BINS[@]}"; do
            bin="${entry%%:*}"
            printf '%s\r\n' "echo [$bin.exe]" "C:\\bare\\$bin-v$version-$target\\$bin.exe --version" \
                'echo [exit] %ERRORLEVEL%'
        done
        printf '%s\r\n' 'echo [control.exe]' 'C:\bare\control.exe' 'echo [exit] %ERRORLEVEL%' 'echo [done]'
    } > "$work/run.cmd"
    # The directory as Windows names it, for Docker. Git Bash would rewrite the arguments that look like POSIX
    # paths (`/c`, the mount): MSYS_NO_PATHCONV turns that off for this one program.
    mount="$(cd "$work" && pwd -W)"
    mount="${mount//\//\\}"
    echo "dist: starting v$version for $target in $WINDOWS_BARE_IMAGE"
    docker_engine
    docker pull --quiet "$WINDOWS_BARE_IMAGE" || die "docker cannot pull $WINDOWS_BARE_IMAGE"
    report="$(MSYS_NO_PATHCONV=1 docker run --rm --volume "$mount:C:\\bare:ro" "$WINDOWS_BARE_IMAGE" \
        cmd /c 'C:\bare\run.cmd')" || die "docker cannot run $work/run.cmd in $WINDOWS_BARE_IMAGE: $report"
    printf '%s\n' "$report"
    printf '%s\n' "$report" | bare_report
    rm -rf "${work:?}" || echo "dist: could not remove $work" >&2
}

# Whether the file $1 carries the mark macOS puts on a download (QUARANTINE).
quarantined() {
    xattr -p "$QUARANTINE" "$1" > /dev/null 2>&1
}

# Runs the binary $2 of the unpacked archive in the directory $1, which must carry no quarantine mark, and requires
# its `--version` line; $3 says which way of installing this is.
installed() {
    local binary="$1/$2" said
    if quarantined "$binary"; then
        die "$3: $binary still carries $QUARANTINE, and Gatekeeper refuses such a binary on a user's Mac"
    fi
    said="$("$binary" --version)" || die "$3: $binary --version failed"
    [ "$said" = "$2 $(version)" ] || die "$3: $binary --version printed '$said', not '$2 $(version)'"
}

# Runs the install paths docs/releasing.md gives for macOS (ROADMAP 10.5.17), for this Mac's two archives. The
# binaries are not signed with a Developer ID and not notarized, so Gatekeeper refuses one that carries the quarantine
# mark of a download; what the page documents is how a binary ends up without the mark. <source> is a directory that
# holds the archives, or the `https://` address they are published under (a Release's download address), and each
# archive is fetched from it with curl, as the page says:
# - curl leaves no mark, so neither has the binary `tar -xzf` unpacks: it runs.
# - A browser marks the archive. A copy is marked as Safari does it, and `tar -xzf` must pass the mark on to the
#   binary, which is the state the page warns of; if tar stops doing that, the page is wrong and this fails.
# - Then the page's two remedies: `xattr -d` on the archive before it is unpacked, and `xattr -dr` on a directory
#   that is unpacked already. After each the binary carries no mark and runs.
# What this cannot show: Gatekeeper's refusal itself. GitHub's macOS runners start a marked binary (measured, with
# `spctl --status` saying assessments are enabled and `csrutil status` that System Integrity Protection is
# disabled), so the mark is checked, never the dialog. Nor does any run of the workflow take the `https://` form:
# the job runs before a Release exists, on the run's own archives.
macos_install() {
    local version source target entry bin stem archive address proto
    version="$(version)"
    source="${1:-${DIST_DIR:-target/dist}}"
    [ "$(uname -s)" = Darwin ] \
        || die "macos-install runs the install paths of docs/releasing.md for macOS: this is $(uname -s)"
    case "$(uname -m)" in
        arm64) target=aarch64-apple-darwin ;;
        x86_64) target=x86_64-apple-darwin ;;
        *) die "no macOS archive is built for a $(uname -m) machine" ;;
    esac
    case "$source" in
        https://*)
            address="${source%/}"
            proto='=https'
            ;;
        *)
            [ -d "$source" ] || die "$source is neither a directory nor an https:// address"
            address="$(cd "$source" && pwd)"
            # curl reads the address as a URL, and globs in it: a space, `%`, `#`, `?`, a bracket or a brace in the
            # path is read as something else, or refused with no word about why (measured with curl 8.5.0 on
            # Linux, which reads every other printable ASCII character and letters outside ASCII as they are).
            case "$address" in
                *[[:space:]]* | *[[:cntrl:]]* | *%* | *\#* | *\?* | *\[* | *\]* | *\{* | *\}*)
                    die "$address cannot be written as a file:// address: move the archives to a directory whose path has no space and none of % # ? [ ] { }"
                    ;;
            esac
            address="file://$address"
            proto='=file'
            ;;
    esac
    # Not `local`: the EXIT trap reads it after this function has returned.
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for entry in "${BINS[@]}"; do
        bin="${entry%%:*}"
        stem="$bin-v$version-$target"
        archive="$stem.tar.gz"
        mkdir -p "$scratch/$bin/curl" "$scratch/$bin/browser/as-it-is" "$scratch/$bin/browser/cleared"

        # With curl, in a terminal: no mark on the archive, none on the binary.
        (cd "$scratch/$bin/curl" && curl --proto "$proto" --tlsv1.2 -fsSLO "$address/$archive") \
            || die "curl cannot download $address/$archive"
        if quarantined "$scratch/$bin/curl/$archive"; then
            die "$archive, downloaded with curl, carries $QUARANTINE: docs/releasing.md says curl leaves none"
        fi
        (cd "$scratch/$bin/curl" && tar -xzf "$archive") || die "tar cannot unpack $archive"
        installed "$scratch/$bin/curl/$stem" "$bin" "curl and tar"

        # With a browser: the archive is marked, and tar passes the mark on.
        cp "$scratch/$bin/curl/$archive" "$scratch/$bin/browser/$archive"
        xattr -w "$QUARANTINE" "0083;$(printf '%x' "$(date +%s)");Safari;$(uuidgen)" "$scratch/$bin/browser/$archive" \
            || die "xattr cannot mark $archive as a browser does"
        tar -xzf "$scratch/$bin/browser/$archive" -C "$scratch/$bin/browser/as-it-is"
        quarantined "$scratch/$bin/browser/as-it-is/$stem/$bin" \
            || die "tar did not pass $QUARANTINE from $archive on to $bin: docs/releasing.md says it does"

        # The first remedy: the mark is taken off the archive, which is then unpacked.
        xattr -d "$QUARANTINE" "$scratch/$bin/browser/$archive" \
            || die "xattr -d cannot take $QUARANTINE off $archive"
        tar -xzf "$scratch/$bin/browser/$archive" -C "$scratch/$bin/browser/cleared"
        installed "$scratch/$bin/browser/cleared/$stem" "$bin" "xattr -d on the archive, then tar"

        # The second: it is taken off a directory that was unpacked with it.
        xattr -dr "$QUARANTINE" "$scratch/$bin/browser/as-it-is/$stem" \
            || die "xattr -dr cannot take $QUARANTINE off the unpacked $stem"
        installed "$scratch/$bin/browser/as-it-is/$stem" "$bin" "tar, then xattr -dr on the directory"

        echo "dist: $archive from $address: '$bin $version' after curl and tar, after xattr -d on a marked archive, and after xattr -dr on its unpacked directory; tar passes the mark on"
        # For the log: how the binary is signed (ad hoc by the linker on Apple silicon, not at all on Intel).
        codesign -dv "$scratch/$bin/curl/$stem/$bin" 2>&1 | grep -E '^Signature=|not signed' || true
    done
}

package() {
    local version pin rustc_vv host target out dir suffix entry bin package exe printed stem archive glibc flags dlls
    version="$(version)"
    # A release is built with the rustc flags this script sets and none from the caller's environment. Cargo takes
    # them from the first of these variables that is set, before any configuration file, so one from the caller
    # would replace the flags below, or change a build that sets none, without a word. (A configuration file of the
    # machine, a rustc wrapper or a profile variable is not looked for: the release runners have none.)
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
    holds "$dir" "the archives" "$(names)"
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

# Every file of a release: the ten archives, the checksum file, and a signature of each of the eleven.
assets() {
    local name
    names
    echo "$SUMS"
    for name in $(names) "$SUMS"; do
        echo "$name$BUNDLE"
    done
}

# The names of everything the directory $1 holds, one per line, a name that starts with a dot included. Read with
# globs, not from `ls`: a pattern that matches nothing stays as it is written, and names no file.
entries() {
    local path
    for path in "$1"/* "$1"/.[!.]* "$1"/..?*; do
        if [ -e "$path" ] || [ -L "$path" ]; then
            printf '%s\n' "${path##*/}"
        fi
    done
}

# Fails unless the directory $1 holds exactly the files listed in $3, which $2 names in the message.
holds() {
    local members want
    [ -d "$1" ] || die "$1 is not a directory"
    want="$(printf '%s\n' "$3" | LC_ALL=C sort)"
    members="$(entries "$1" | LC_ALL=C sort)"
    if [ "$members" != "$want" ]; then
        die "$1 does not hold exactly $2 of v$(version). It holds:
$members
Expected:
$want"
    fi
}

# `sha256sum`, or `shasum -a 256` where there is none (macOS): both write and check the same lines.
sha256() {
    if command -v sha256sum > /dev/null; then
        sha256sum "$@"
    elif command -v shasum > /dev/null; then
        shasum -a 256 "$@"
    else
        die "neither sha256sum nor shasum is installed"
    fi
}

# Writes <dir>/SHA256SUMS: one `<sha256>  <archive>` line for each of the ten archives, sorted by name.
checksums() {
    local dir name sorted
    dir="${1:-${DIST_DIR:-target/dist}}"
    holds "$dir" "the archives" "$(names)"
    sorted="$(names | LC_ALL=C sort)"
    # Hashed from inside the directory, so a line names a file and not a path; written beside the directory (its
    # path without a last `/`) and moved in once every archive is hashed, so a run that fails leaves no file. A
    # file that cannot be written there is a failure too (`||` sees the redirection's, `if !` would not).
    dir="${dir%/}"
    (
        cd "$dir"
        for name in $sorted; do
            sha256 "$name" || exit 1
        done
    ) > "$dir.$SUMS" || {
        rm -f "$dir.$SUMS" 2> /dev/null || true
        die "could not hash the archives of $dir into $dir.$SUMS"
    }
    mv "$dir.$SUMS" "$dir/$SUMS"
    echo "dist: $dir/$SUMS lists $(wc -l < "$dir/$SUMS" | tr -d ' ') archives"
}

# The checksum file of the directory $1 names the ten archives and nothing else, one line each, and the command
# docs/releasing.md gives a user passes on it.
check_sums() {
    local want listed said
    want="$(names | LC_ALL=C sort)"
    listed="$(sed -n 's/^[0-9a-f]\{64\}  \(.*\)$/\1/p' "$1/$SUMS")"
    if [ "$listed" != "$want" ] || [ "$(wc -l < "$1/$SUMS" | tr -d ' ')" != "$(printf '%s\n' "$want" | wc -l | tr -d ' ')" ]; then
        die "$1/$SUMS is not one \`<sha256>  <archive>\` line for each archive of v$(version), sorted by name"
    fi
    # The tool's own lines say which file: all but its `<file>: OK` ones go into the message.
    said="$(cd "$1" && sha256 -c "$SUMS" 2>&1)" \
        || die "$1: an archive does not match $SUMS: $(printf '%s\n' "$said" | { grep -v ': OK$' || true; } | tr '\n' ' ')"
}

# Writes at $2 a copy of the file $1 with one byte changed, in the middle: the same size, another content.
tamper() {
    local size offset byte
    cp "$1" "$2"
    size="$(wc -c < "$1" | tr -d ' ')"
    [ "$size" -gt 0 ] || die "$1 is empty"
    offset=$((size / 2))
    byte="$(od -An -tu1 -j "$offset" -N 1 "$1" | tr -d ' ')"
    # shellcheck disable=SC2059 # the format is the byte, as an octal escape
    printf "\\$(printf '%03o' $(((byte + 1) % 256)))" | dd of="$2" bs=1 seek="$offset" conv=notrunc 2> /dev/null
    if cmp -s "$1" "$2"; then
        die "the copy of $1 with one byte changed is the same file"
    fi
}

# The repository's address: `repository` of [workspace.package].
repository() {
    local repository
    repository="$(sed -n 's/^repository = "\(.*\)"$/\1/p' Cargo.toml)"
    if [ -z "$repository" ] || [ "$(printf '%s\n' "$repository" | wc -l | tr -d ' ')" != 1 ]; then
        die "expected one \`repository = \"...\"\` line in Cargo.toml ([workspace.package])"
    fi
    printf '%s\n' "$repository"
}

# The identity a signature of this release must carry: the release workflow of this repository, run on the release's
# tag. On a tag that is `refs/tags/v<version>`, written out here and never read from the run, so it is the string
# docs/releasing.md gives a user. A dry run signs as the ref it runs on (`refs/pull/<n>/merge`, a branch), which no
# release has: its signatures verify here and not with the documented command.
identity() {
    local version ref repository
    version="$(version)"
    repository="$(repository)"
    if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
        ref="refs/tags/v$version"
    else
        ref="${GITHUB_REF:-}"
        [ -n "$ref" ] || die "no GITHUB_REF: a signature is checked against the ref of the release workflow's run"
    fi
    printf '%s\n' "$repository/.github/workflows/release.yml@$ref"
}

# The command docs/releasing.md gives a user, for the file $1 and its bundle $2 (identity $3).
cosign_verify() {
    cosign verify-blob "$1" --bundle "$2" --certificate-identity "$3" --certificate-oidc-issuer "$ISSUER"
}

# Downloads the pinned cosign into the directory $1 and checks it against its SHA-256. The workflow's jobs that sign
# or verify run on Linux x86_64, and nothing else is downloaded for.
cosign_install() {
    local dir="${1:-}" url
    [ -n "$dir" ] || die "usage: scripts/dist.sh cosign-install <dir>"
    [ "$(uname -sm)" = "Linux x86_64" ] || die "cosign-install downloads the Linux x86_64 binary, and this is $(uname -sm)"
    url="https://github.com/sigstore/cosign/releases/download/v$COSIGN_VERSION/cosign-linux-amd64"
    mkdir -p "$dir"
    curl --proto '=https' --tlsv1.2 -fsSL -o "$dir/cosign" "$url"
    (cd "$dir" && echo "$COSIGN_SHA256  cosign" | sha256sum -c - > /dev/null) \
        || die "$url is not the cosign with SHA-256 $COSIGN_SHA256"
    chmod +x "$dir/cosign"
    echo "dist: $dir/cosign is cosign v$COSIGN_VERSION"
}

# Checks the unsigned half of a release in <dir>, the ten archives and SHA256SUMS: the checksums match, and a copy
# of each archive with one byte changed fails them.
verify_checksums() {
    local dir name
    dir="${1:-${DIST_DIR:-target/dist}}"
    holds "$dir" "the archives and $SUMS" "$(names; echo "$SUMS")"
    check_sums "$dir"
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for name in $(names); do
        changed "$dir" "$name"
        if (cd "$scratch/changed" && sha256 -c "$SUMS" > /dev/null 2>&1); then
            die "$name with one byte changed still matches $SUMS"
        fi
    done
    echo "dist: $dir/$SUMS matches the $(names | wc -l | tr -d ' ') archives, and none with one byte changed"
}

# Makes $scratch/changed a copy of the release directory $1 in which the file $2 has one byte changed (the other
# files are links to the originals).
changed() {
    local dir name
    dir="$(cd "$1" && pwd)"
    rm -rf "$scratch/changed"
    mkdir "$scratch/changed"
    for name in $(entries "$dir"); do
        if [ "$name" = "$2" ]; then
            tamper "$dir/$name" "$scratch/changed/$name"
        else
            ln -s "$dir/$name" "$scratch/changed/$name"
        fi
    done
}

# Signs SHA256SUMS and each archive of <dir> with cosign, keyless: one `<file>.sigstore.json` beside each. Only the
# release workflow's `sign` job can: the signature is made with the identity token GitHub gives that job, and each
# one is a public, permanent entry in Sigstore's transparency log.
sign() {
    local dir name
    dir="${1:-${DIST_DIR:-target/dist}}"
    holds "$dir" "the archives and $SUMS" "$(names; echo "$SUMS")"
    check_sums "$dir"
    [ -n "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" ] \
        || die "no identity token to sign with: the release workflow's sign job signs (docs/releasing.md)"
    command -v cosign > /dev/null || die "cosign is not installed (scripts/dist.sh cosign-install <dir>)"
    for name in $(names) "$SUMS"; do
        cosign sign-blob --yes --bundle "$dir/$name$BUNDLE" "$dir/$name" > /dev/null \
            || die "cosign could not sign $name"
        echo "dist: signed $name"
    done
}

# Checks a whole release in <dir>, the twenty-two files `assets` prints: the checksums match, each signature
# verifies with the documented command for this release's identity, and a copy of each archive with one byte changed
# fails both, as a changed SHA256SUMS fails its signature.
verify_release() {
    local dir name who out
    dir="${1:-${DIST_DIR:-target/dist}}"
    holds "$dir" "the assets" "$(assets)"
    check_sums "$dir"
    who="$(identity)"
    command -v cosign > /dev/null || die "cosign is not installed (scripts/dist.sh cosign-install <dir>)"
    for name in $(names) "$SUMS"; do
        out="$(cosign_verify "$dir/$name" "$dir/$name$BUNDLE" "$who" 2>&1)" \
            || die "$name: its signature does not verify for $who: $out"
    done
    echo "dist: $(names | wc -l | tr -d ' ') archives and $SUMS are signed by $who"
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for name in $(names) "$SUMS"; do
        changed "$dir" "$name"
        if [ "$name" != "$SUMS" ] && (cd "$scratch/changed" && sha256 -c "$SUMS" > /dev/null 2>&1); then
            die "$name with one byte changed still matches $SUMS"
        fi
        if cosign_verify "$scratch/changed/$name" "$dir/$name$BUNDLE" "$who" > /dev/null 2>&1; then
            die "$name with one byte changed still verifies with its signature"
        fi
    done
    echo "dist: no archive with one byte changed passes its checksum or its signature, and no changed $SUMS its signature"
}

# The release notes: the section of the version in the changelog $1 (default CHANGELOG.md), without its heading. A
# tag needs that section (docs/releasing.md, step 5). A dry run of a version without one prints `[Unreleased]`, so
# the same lines are read. GitHub refuses release notes over 125 000 characters: a section is cut before the first
# entry (`- `) or heading (`#`) that starts past NOTES_LIMIT bytes, so that no entry is cut in two, or else before
# the line that would pass NOTES_MAX (an entry of tens of thousands of bytes), with a last line that says where the
# rest is. What a release must say first belongs at the top of its section.
notes() {
    local file="${1:-CHANGELOG.md}" version heading text rest
    version="$(version)"
    [ -f "$file" ] || die "$file is not a file"
    rest="(Cut here: the notes of a GitHub Release hold 125 000 characters. The whole list is the section [$version] of CHANGELOG.md at this tag: $(repository)/blob/v$version/CHANGELOG.md)"
    for heading in "## [$version]" "## [Unreleased]"; do
        text="$(awk -v heading="$heading" '
            index($0, heading) == 1 { on = 1; next }
            on && (/^## \[/ || /^<!--/ || /^\[[^]]*\]: /) { exit }
            on { print }
        ' "$file")"
        if [ -n "$(printf '%s' "$text" | tr -d '[:space:]')" ]; then
            # awk reads the text to its end after the cut: a reader that left would break the pipe, and the
            # writer's failure is this command's (pipefail; seen in the workflow's first signing run).
            printf '%s\n' "$text" | LC_ALL=C awk -v limit="$NOTES_LIMIT" -v max="$NOTES_MAX" -v rest="$rest" '
                cut { next }
                (size > limit && /^(- |#)/) ||
                size + length($0) + 1 > max { print ""; print rest; cut = 1; next }
                { size += length($0) + 1; print }
            '
            return
        fi
        if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
            die "$file has no section \`$heading\` with text: the release notes of v$version (docs/releasing.md)"
        fi
    done
    die "$file has no section \`## [$version]\` or \`## [Unreleased]\` with text"
}

# Publishes the release in <dir> as a GitHub Release, on its tag and nowhere else: a draft with the twenty-two
# assets, which are downloaded again, compared and checked as `verify-release` checks them, and only then published.
# A failure before that leaves a draft (delete it before the job is run again). Without a tag this prints what it
# would run and calls nothing. The notes are read from the changelog $2 (default CHANGELOG.md).
publish() {
    local version dir tag text name found
    version="$(version)"
    dir="${1:-${DIST_DIR:-target/dist}}"
    holds "$dir" "the assets" "$(assets)"
    tag="v$version"
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    notes "${2:-}" > "$scratch/notes.md"
    set -- release create "$tag" --verify-tag --draft --title "$tag" --notes-file "$scratch/notes.md"
    case "$version" in
        *-*) set -- "$@" --prerelease ;;
    esac
    if [ "${GITHUB_REF_TYPE:-}" != tag ]; then
        echo "dist: a dry run publishes nothing. On the tag $tag it would run:"
        echo "  gh release view $tag and gh api of the list of releases, and stop if either finds a Release or a draft"
        echo "  gh $* <the $(assets | wc -l | tr -d ' ') assets>"
        echo "  gh release download $tag, the checks of verify-release on the download, gh release edit $tag --draft=false"
        echo "dist: with these release notes ($(wc -l < "$scratch/notes.md" | tr -d ' ') lines):"
        sed -n '1,5p' "$scratch/notes.md"
        return
    fi
    command -v gh > /dev/null || die "gh is not installed"
    # `gh release create --draft` does not refuse a tag that has a Release or a draft already: a second draft
    # would be made, and the download and the publication below name the tag, not one of the two. Only gh's own
    # `release not found` says there is none: any other failure of the question stops here too.
    if found="$(gh release view "$tag" 2>&1)"; then
        die "a Release or a draft of $tag exists: delete it first, \`gh release delete $tag\` (docs/releasing.md)"
    fi
    case "$found" in
        *"release not found"*) ;;
        *) die "could not ask whether $tag has a Release or a draft: $found" ;;
    esac
    # gh says `release not found` also when the Release is not found and its own question about drafts failed
    # (ROADMAP 10.5.26), so the list of releases is asked too: it holds the drafts for a token with push access, as
    # the release job's is. `{owner}/{repo}` is the repository `gh release create` uses (GH_REPO in the workflow).
    # The list is read to its end (no `grep -q`).
    if ! found="$(gh api --paginate 'repos/{owner}/{repo}/releases?per_page=100' --jq '.[].tag_name' 2> "$scratch/asked")"; then
        die "could not ask GitHub for the releases and drafts of $tag: $(cat "$scratch/asked")"
    fi
    if [ "$(printf '%s\n' "$found" | grep -c -x -F -e "$tag" || true)" != 0 ]; then
        die "a Release or a draft of $tag exists: delete it first, \`gh release delete $tag\` (docs/releasing.md)"
    fi
    for name in $(assets); do
        set -- "$@" "$dir/$name"
    done
    gh "$@"
    mkdir "$scratch/published"
    gh release download "$tag" --dir "$scratch/published"
    for name in $(assets); do
        cmp -s "$dir/$name" "$scratch/published/$name" || die "$name of the draft is not the file that was uploaded"
    done
    # In a subshell: it has a scratch directory and an EXIT trap of its own.
    (verify_release "$scratch/published")
    gh release edit "$tag" --draft=false
    echo "dist: published $tag with $(assets | wc -l | tr -d ' ') assets"
}

# Whether this run of the release workflow signs, `true` or `false`, from GitHub's variables and, for a pull
# request, the files it changes (one per line on stdin) and the repository of its branch (PR_HEAD_REPOSITORY). A
# pushed tag and a manual run on a branch sign; a manual run on a tag fails. A pull request signs when it changes the
# workflow or this script and comes from this repository: every signature is a permanent public log entry, so a
# dependency bump or a release PR leaves none, and a fork's pull request gets no identity token.
signing() {
    local ours
    case "${GITHUB_EVENT_NAME:-}" in
        push)
            if [ "${GITHUB_REF_TYPE:-}" = tag ]; then echo true; else echo false; fi
            ;;
        workflow_dispatch)
            # GitHub would give a manual run on a tag that tag's identity: its signatures, of archives that are not
            # the release's, would verify with the documented command.
            if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
                die "a manual run on the tag ${GITHUB_REF_NAME:-} would sign as that release: a release is the run its tag's push started (docs/releasing.md)"
            fi
            echo true
            ;;
        pull_request)
            # The list is read to its end (no `grep -q`): a reader that left at the first match would break the
            # pipe of whoever writes a long one.
            ours="$(grep -c -x -F -e .github/workflows/release.yml -e scripts/dist.sh || true)"
            if [ -n "${GITHUB_REPOSITORY:-}" ] && [ "${PR_HEAD_REPOSITORY:-}" = "$GITHUB_REPOSITORY" ] \
                && [ "${ours:-0}" != 0 ]; then
                echo true
            else
                echo false
            fi
            ;;
        *) echo false ;;
    esac
}

case "${1:-}" in
    version) version ;;
    names) names ;;
    package) package "${2:-}" ;;
    verify) verify "${2:-}" ;;
    glibc) glibc ;;
    imports) imports ;;
    bare-windows) bare_windows "${2:-}" ;;
    bare-report) bare_report ;;
    macos-install) macos_install "${2:-}" ;;
    assets) assets ;;
    checksums) checksums "${2:-}" ;;
    verify-checksums) verify_checksums "${2:-}" ;;
    signing) signing ;;
    identity) identity ;;
    cosign-install) cosign_install "${2:-}" ;;
    sign) sign "${2:-}" ;;
    verify-release) verify_release "${2:-}" ;;
    notes) notes "${2:-}" ;;
    publish) publish "${2:-}" "${3:-}" ;;
    *) die "usage: scripts/dist.sh version | names | assets | package [<target>] | verify [<dir>] | glibc | imports | bare-windows [<dir>] | bare-report | macos-install [<source>] | checksums [<dir>] | verify-checksums [<dir>] | signing | identity | cosign-install <dir> | sign [<dir>] | verify-release [<dir>] | notes [<changelog>] | publish [<dir>] [<changelog>]" ;;
esac
