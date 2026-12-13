#!/usr/bin/env bash
# The lint of the repository's shell scripts and workflows (ROADMAP 10.5.24): shellcheck on `scripts/*.sh`, and
# actionlint on `.github/workflows/`, which checks each workflow's syntax, expressions and job conditions and gives
# each `run:` block it takes for bash or sh to shellcheck (less seven codes it always leaves out: SC1091, SC2194,
# SC2050, SC2153, SC2154, SC2157, SC2043). It takes a block for PowerShell, and gives it to nothing, in a job whose
# `runs-on` is a `windows-*` label and that names no `shell: bash` (ci.yml's `test-windows`); a job that runs on
# `${{ matrix.os }}` is read as bash on every leg, whatever shell a leg runs it in, so a step written for a Windows
# leg there names `shell: bash` (release.yml's `bare-windows` step does; the one step of `build` without a shell,
# `rustup toolchain install`, is the same line in bash and in PowerShell). CI's lint job and `just lint` (so
# `just check`) run this file with no argument.
#
#   scripts/lint.sh            all of the below, in this order
#   scripts/lint.sh tools      download the pinned shellcheck and actionlint into target/tools (or $LINT_TOOLS), each
#                              checked against its SHA-256, unpack them and print the two paths
#   scripts/lint.sh scripts    shellcheck on scripts/*.sh: a finding of any severity fails
#   scripts/lint.sh workflows  actionlint on .github/workflows/: any finding fails, one of shellcheck in a `run:`
#                              block included
#   scripts/lint.sh seeded     the two tools fail when they should: a copy of each script with one finding added
#                              fails shellcheck, and a workflow with a wrong expression and a `run:` line with a
#                              finding fails actionlint on both
#
# The tools are downloads pinned here by version and SHA-256, for the four machines below, and not the ones a runner
# image or a package manager has: the image's shellcheck changes with the image (0.11.0 on `ubuntu-latest` and 0.9.0
# on `ubuntu-24.04` in December 2026), no image has actionlint, and a finding should not depend on which machine
# looked. An archive is downloaded once and kept under target/tools; every run checks its SHA-256 again and unpacks
# it again, so the binary that runs comes from the pinned bytes. A bash script, not a `cargo xtask` command, as
# scripts/dist.sh is (ADR-0003's amendment): it downloads two programs and runs them, and xtask has no HTTP client
# and no SHA-256. `cargo test -p xtask` (xtask/src/repo_checks/lint.rs) holds the pins to their form, CI and the
# justfile to this file, and runs it with stand-ins for curl and for the two tools. Written for bash 3.2 (macOS);
# needs curl, tar, and sha256sum or shasum.
set -euo pipefail

# The two tools, and for each machine (`uname -sm`) the part of its archive's name that names the machine and the
# archive's SHA-256: `<system> <machine>|<part>|<sha256>`. shellcheck publishes no checksum file: its numbers are
# the digests GitHub's API gives for the release's assets, which the downloads matched (2026-12-13). actionlint's
# are those of its `actionlint_<version>_checksums.txt`.
SHELLCHECK_VERSION=0.12.0
SHELLCHECK_ARCHIVES=(
    'Linux x86_64|linux.x86_64|11b3672390576d2dc9d7172d52d51a90f917100b07e0f840a1a96bcc6bc9294e'
    'Linux aarch64|linux.aarch64|67c620344c90f87fe229844d537bc45499c9e6bb93efeb136d0ccf05b6f51aed'
    'Darwin arm64|darwin.aarch64|c014f7e5f766d68c9ce6f2cd322f8c2b7e531dc7ad7f008b30ec76b6d606a307'
    'Darwin x86_64|darwin.x86_64|5d7d970bb3b1f4bbc085bb832931732628969873df9e13678cd0204ab540fc65'
)
ACTIONLINT_VERSION=1.7.12
ACTIONLINT_ARCHIVES=(
    'Linux x86_64|linux_amd64|8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8'
    'Linux aarch64|linux_arm64|325e971b6ba9bfa504672e29be93c24981eeb1c07576d730e9f7c8805afff0c6'
    'Darwin arm64|darwin_arm64|aba9ced2dee8d27fecca3dc7feb1a7f9a52caefa1eb46f3271ea66b6e0e6953f'
    'Darwin x86_64|darwin_amd64|5b44c3bc2255115c9b69e30efc0fecdf498fdb63c5d58e17084fd5f16324c644'
)

cd "$(dirname "$0")/.."

# A caller's options for shellcheck would change what it reports, here and inside actionlint.
unset SHELLCHECK_OPTS

die() {
    echo "lint: $*" >&2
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

# Prints `<part> <sha256>` of this machine's entry among the entries given, the pins of the tool $1.
pinned() {
    local tool="$1" machine entry
    shift
    machine="$(uname -sm)"
    for entry in "$@"; do
        if [ "${entry%%|*}" = "$machine" ]; then
            entry="${entry#*|}"
            echo "${entry%%|*} ${entry#*|}"
            return
        fi
    done
    die "no $tool is pinned for this machine ($machine): scripts/lint.sh runs on Linux and macOS, x86_64 and 64-bit Arm"
}

# Whether the file $1 has the SHA-256 $2.
matches() {
    local sum
    sum="$(sha256 "$1")" || return 1
    [ "${sum%% *}" = "$2" ]
}

# Puts the tool $1 of version $2 under the tools directory and prints the path of its binary: the archive named $3
# is downloaded from $4 unless a copy with the SHA-256 $5 is there already, checked against that number, and
# unpacked afresh; the binary is the archive's member $6, and it must say its version when asked with $7. It is
# unpacked beside its place and moved there in one step: another run in the same checkout that is using the binary
# keeps the file it started, and finds no moment without one.
fetch() {
    local tool="$1" version="$2" archive="$3" url="$4" sum="$5" member="$6" ask="$7" dir part fresh said
    dir="$TOOLS/$tool-$version"
    mkdir -p "$TOOLS"
    if ! [ -f "$TOOLS/$archive" ] || ! matches "$TOOLS/$archive" "$sum"; then
        command -v curl > /dev/null || die "curl is not installed: it downloads $url"
        # Into a file of this run's own, moved to the archive's name once it is the pinned one: two runs that
        # download at once do not write into, or remove, each other's file.
        part="$(mktemp "$TOOLS/$archive.XXXXXX")" || die "could not make a file beside $TOOLS/$archive"
        if ! curl --proto '=https' --tlsv1.2 -fsSL -o "$part" "$url"; then
            rm -f "$part"
            die "could not download $url"
        fi
        if ! matches "$part" "$sum"; then
            rm -f "$part"
            die "$url is not the $tool with SHA-256 $sum"
        fi
        mv -f "$part" "$TOOLS/$archive"
    fi
    fresh="$(mktemp -d "$dir.XXXXXX")" || die "could not make a directory beside $dir"
    if ! tar -xzf "$TOOLS/$archive" -C "$fresh"; then
        rm -rf "$fresh"
        die "could not unpack $TOOLS/$archive"
    fi
    if ! [ -x "$fresh/$member" ]; then
        rm -rf "$fresh"
        die "$TOOLS/$archive holds no executable $member"
    fi
    if ! said="$("$fresh/$member" "$ask" 2>&1)"; then
        rm -rf "$fresh"
        die "$member of $TOOLS/$archive $ask failed: $said"
    fi
    case "$said" in
        *"$version"*) ;;
        *)
            rm -rf "$fresh"
            die "$member of $TOOLS/$archive is not $tool $version: $said"
            ;;
    esac
    mkdir -p "$(dirname "$dir/$member")"
    if ! mv -f "$fresh/$member" "$dir/$member"; then
        rm -rf "$fresh"
        die "could not put $member at $dir/$member"
    fi
    rm -rf "$fresh"
    printf '%s\n' "$dir/$member"
}

# Installs both tools and sets SHELLCHECK and ACTIONLINT to their binaries.
tools() {
    local pin part sum
    TOOLS="${LINT_TOOLS:-target/tools}"
    pin="$(pinned shellcheck "${SHELLCHECK_ARCHIVES[@]}")"
    part="${pin% *}"
    sum="${pin#* }"
    SHELLCHECK="$(fetch shellcheck "$SHELLCHECK_VERSION" "shellcheck-v$SHELLCHECK_VERSION.$part.tar.gz" \
        "https://github.com/koalaman/shellcheck/releases/download/v$SHELLCHECK_VERSION/shellcheck-v$SHELLCHECK_VERSION.$part.tar.gz" \
        "$sum" "shellcheck-v$SHELLCHECK_VERSION/shellcheck" --version)"
    pin="$(pinned actionlint "${ACTIONLINT_ARCHIVES[@]}")"
    part="${pin% *}"
    sum="${pin#* }"
    ACTIONLINT="$(fetch actionlint "$ACTIONLINT_VERSION" "actionlint_${ACTIONLINT_VERSION}_$part.tar.gz" \
        "https://github.com/rhysd/actionlint/releases/download/v$ACTIONLINT_VERSION/actionlint_${ACTIONLINT_VERSION}_$part.tar.gz" \
        "$sum" actionlint -version)"
}

# Runs shellcheck as every run here does: without a configuration file of the caller, and with the lowest severity
# named, so a finding of any (error, warning, info, style) is a failure.
shellcheck() {
    "$SHELLCHECK" --norc --severity=style "$@"
}

# Runs actionlint as every run here does: with the pinned shellcheck for the `run:` blocks, and without pyflakes
# (no workflow runs Python, and a pyflakes the machine happens to have is not pinned). When actionlint cannot run
# the shellcheck it is given, it drops that rule without a word: `tools` has run this one, and `seeded` fails when
# the rule is off. (A comment line here never starts with the word shellcheck: the tool reads such a line as a
# directive.)
actionlint() {
    "$ACTIONLINT" -no-color -shellcheck "$SHELLCHECK" -pyflakes "" "$@"
}

lint_scripts() {
    local file
    for file in scripts/*.sh; do
        [ -f "$file" ] || die "scripts/*.sh names no file"
    done
    shellcheck scripts/*.sh || die "shellcheck has findings in scripts/*.sh (above)"
    echo "lint: shellcheck $SHELLCHECK_VERSION has no finding in: $(echo scripts/*.sh)"
}

lint_workflows() {
    local file
    for file in .github/workflows/*.yml; do
        [ -f "$file" ] || die ".github/workflows/*.yml names no file"
    done
    actionlint || die "actionlint has findings in .github/workflows/ (above)"
    echo "lint: actionlint $ACTIONLINT_VERSION has no finding in: $(echo .github/workflows/*.yml)"
}

# What a green lint rests on: each tool fails on a finding. A copy of each script with an unquoted expansion added
# (SC2086, of severity info) fails shellcheck with that code; and a workflow whose first step has an expression that
# names a property GitHub does not have, and whose second has the same unquoted expansion, fails actionlint with a
# finding of each kind, so its shellcheck rule is on.
seeded() {
    local file copy said
    # Not `local`: the EXIT trap reads it after this function has returned.
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for file in scripts/*.sh; do
        copy="$scratch/${file##*/}"
        cp "$file" "$copy"
        # shellcheck disable=SC2016 # the line is written as it is, not expanded here
        printf '%s\n' 'echo $1' >> "$copy"
        if said="$(shellcheck "$copy" 2>&1)"; then
            die "a copy of $file with an unquoted \$1 added passes shellcheck"
        fi
        case "$said" in
            *SC2086*) ;;
            *) die "shellcheck fails on a copy of $file with an unquoted \$1 added, but not with SC2086: $said" ;;
        esac
    done
    cat > "$scratch/seeded.yml" << 'EOF'
name: seeded
on: push
jobs:
  seeded:
    runs-on: ubuntu-24.04
    steps:
      - run: echo "${{ github.no_such_property }}"
      - run: echo $HOME
EOF
    if said="$(actionlint "$scratch/seeded.yml" 2>&1)"; then
        die "a workflow with a wrong expression and an unquoted \$HOME passes actionlint"
    fi
    case "$said" in
        *"[expression]"*) ;;
        *) die "actionlint does not report the wrong expression of the seeded workflow: $said" ;;
    esac
    case "$said" in
        *SC2086*"[shellcheck]"*) ;;
        *) die "actionlint does not report shellcheck's finding in the seeded workflow's \`run:\` line: $said" ;;
    esac
    echo "lint: a script and a workflow with a finding added each fail"
}

case "${1:-}" in
    "")
        tools
        lint_scripts
        lint_workflows
        seeded
        ;;
    tools)
        tools
        printf '%s\n' "$SHELLCHECK" "$ACTIONLINT"
        ;;
    scripts)
        tools
        lint_scripts
        ;;
    workflows)
        tools
        lint_workflows
        ;;
    seeded)
        tools
        seeded
        ;;
    *) die "usage: scripts/lint.sh [tools | scripts | workflows | seeded]" ;;
esac
