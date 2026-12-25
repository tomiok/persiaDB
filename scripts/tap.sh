#!/usr/bin/env bash
# The Homebrew formulae of a Release (ROADMAP 10.5.6): `Formula/persia.rb` and `Formula/persia-server.rb` of the tap
# https://github.com/tomiok/homebrew-persia, each installing the release archive of the machine it runs on, with the
# `sha256` of each archive read from the release's checksum file.
#
#   bash scripts/tap.sh <tag> <tap directory> [--no-signature]
#
#   <tag>             the tag of a published Release: `vX.Y.Z`, or `vX.Y.Z-<pre>` (the tap follows the newest
#                     Release, a pre-release included, once it has been run for it)
#   <tap directory>   a checkout of the tap: the two formulae are written under its `Formula/`, and nothing else is
#   --no-signature    write the formulae without checking the release's signature, when cosign is not installed.
#                     What they hold then rests on the download alone
#
# What it does, in this order. It stops at the first step that fails. Until both formulae are whole (steps 1 to 3)
# no file of the tap is written; step 4 can stop between its two moves:
#
# 1. Downloads, with curl over HTTPS only, the release's checksum file `SHA256SUMS` and, unless `--no-signature`,
#    the signature of that file, `SHA256SUMS.sigstore.json`, into a directory of its own. It downloads no archive.
# 2. Checks the signature with cosign, with the command docs/releasing.md ("Verifying a download") gives a user and
#    scripts/install.sh runs: `SHA256SUMS` was signed by the release workflow of the repository, run on the tag.
#    Without cosign on the PATH, with one older than 3.1.3 (GHSA-fx35-mq7g-6g98), or with one whose version it
#    cannot read, it stops before any download, unless `--no-signature` says to go on without that check, which it
#    then reports.
# 3. Reads the line of each of the eight archives a formula names (the two binaries, on macOS and Linux, x86_64 and
#    64-bit Arm; Homebrew does not run on Windows): exactly one line each, or it stops.
# 4. Writes both formulae beside their places and moves them there, the second only after the first. The two moves
#    are not one step: when the second fails, `persia.rb` is the new one and `persia-server.rb` is as it was, no
#    copy is left beside them, and the script fails (the tap's workflow then stops before its commit step).
#
# A formula holds no `version` line: Homebrew reads the version from the archive's address, and its audit refuses a
# line that repeats it. `persia-server`'s description says what the binary is, and nothing that a later release
# makes false: no milestone, no list of the calls it serves (the binary of v0.1.0-alpha was a placeholder that
# answered only `--version`, and its formula said so).
#
# A script, not a `cargo xtask` command (ADR-0003's amendment of 2026-12-19): it runs in the tap's own workflow, on a
# checkout of this repository that builds nothing, and xtask has neither an HTTP client nor a cosign. No workflow of
# this repository runs it, and it is not scripts/dist.sh, so a change to it signs nothing (docs/releasing.md,
# "Homebrew"). `cargo test -p xtask` (xtask/src/repo_checks/tap.rs) holds its targets and binaries to scripts/dist.sh,
# its cosign command to scripts/install.sh, and runs it with stand-ins for curl, cosign and mv: what it writes for the
# `SHA256SUMS` of v0.1.0-alpha is held there byte for byte. Written for bash 3.2 (macOS, where those tests also run);
# it needs curl, sed and mktemp, and cosign for the signature.
set -euo pipefail

REPOSITORY=https://github.com/tomiok/persiaDB
HOMEPAGE=https://tomiok.github.io/persiaDB/
LICENSE=Apache-2.0
ISSUER=https://token.actions.githubusercontent.com

# `<binary>|<class>|<description>`: a formula `<binary>.rb` for each binary scripts/dist.sh archives. Homebrew names
# the class after the file, and its audit wants a description of at most 80 characters that starts with a capital,
# with neither an article nor the formula's name, and ends without a full stop.
FORMULAE=(
    "persia|Persia|Command-line tool of Persia DB, an embedded single-file search database"
    "persia-server|PersiaServer|Server of Persia DB over gRPC, an embedded single-file search database"
)
# `<system>:<architecture>:<target>`: the `on_<system>` and `on_<architecture>` blocks of a formula, and the target
# of scripts/dist.sh whose archive that machine installs. Every target of a release but Windows.
PLATFORMS=(
    macos:arm:aarch64-apple-darwin
    macos:intel:x86_64-apple-darwin
    linux:arm:aarch64-unknown-linux-gnu
    linux:intel:x86_64-unknown-linux-gnu
)

die() {
    echo "tap.sh: $*" >&2
    exit 1
}

say() {
    echo "tap.sh: $*"
}

USAGE="usage: bash scripts/tap.sh <tag> <tap directory> [--no-signature]"

usage() {
    echo "$USAGE" >&2
    exit 2
}

# Downloads the address $1 into the file $2, over HTTPS only.
fetch() {
    curl --proto '=https' --tlsv1.2 -fsSL -o "$2" "$1" || die "could not download $1"
}

# The SHA-256 the checksum file lists for the archive $1: its own line, `<sha256>  <name>`, exactly one.
sum_of() {
    local pattern="${1//./\\.}" sum
    sum="$(sed -n "s/^\([0-9a-f]\{64\}\)  $pattern\$/\1/p" "$scratch/SHA256SUMS")"
    case "$sum" in
        "") die "SHA256SUMS of $tag has no line for $1" ;;
        *"
"*) die "SHA256SUMS of $tag has more than one line for $1" ;;
    esac
    echo "$sum"
}

# The formula of the binary $1, with the class name $2 and the description $3, on standard output.
formula() {
    local binary="$1" class="$2" desc="$3" system platform arch target archive sum
    cat << RUBY
# Written by scripts/tap.sh of $REPOSITORY from the SHA256SUMS of its Release $tag.
# Not edited by hand: the tap's \`update\` workflow writes it again for each Release.
class $class < Formula
  desc "$desc"
  homepage "$HOMEPAGE"
  license "$LICENSE"
RUBY
    for system in macos linux; do
        printf '\n  on_%s do\n' "$system"
        for platform in "${PLATFORMS[@]}"; do
            [ "${platform%%:*}" = "$system" ] || continue
            target="${platform##*:}"
            arch="${platform#*:}"
            arch="${arch%%:*}"
            archive="$binary-$tag-$target.tar.gz"
            sum="$(sum_of "$archive")"
            printf '    on_%s do\n      url "%s"\n      sha256 "%s"\n    end\n' \
                "$arch" "$REPOSITORY/releases/download/$tag/$archive" "$sum"
        done
        printf '  end\n'
    done
    cat << RUBY

  def install
    bin.install "$binary"
  end

  test do
    assert_equal "$binary #{version}\n", shell_output("#{bin}/$binary --version")
  end
end
RUBY
}

tag=
tap=
signature=yes
while [ "$#" -gt 0 ]; do
    case "$1" in
        --no-signature) signature=no ;;
        -h | --help)
            echo "$USAGE"
            exit 0
            ;;
        -*)
            echo "tap.sh: unknown argument: $1" >&2
            usage
            ;;
        *)
            if [ -z "$tag" ]; then
                tag="$1"
            elif [ -z "$tap" ]; then
                tap="$1"
            else
                echo "tap.sh: unknown argument: $1" >&2
                usage
            fi
            ;;
    esac
    shift
done
[ -n "$tag" ] && [ -n "$tap" ] || usage

# The tag of a release, `v` and a version, as scripts/install.sh reads one: it goes into addresses and into Ruby.
case "$tag" in
    v*) version="${tag#v}" ;;
    *) die "not the tag of a release (vX.Y.Z): $tag" ;;
esac
case "$version" in
    "" | *[!0-9A-Za-z.-]* | .* | *..*) die "not the tag of a release (vX.Y.Z): $tag" ;;
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) die "not the tag of a release (vX.Y.Z): $tag" ;;
esac
[ -d "$tap" ] || die "$tap is not a directory: give a checkout of the tap"

command -v curl > /dev/null 2>&1 || die "curl is not installed: it downloads the release's checksum file"
if [ "$signature" = yes ] && ! command -v cosign > /dev/null 2>&1; then
    die "cosign is not installed, so the release's signature cannot be checked: install cosign \
(https://docs.sigstore.dev/cosign/system_config/installation/), or run again with --no-signature to write the \
formulae from an unchecked SHA256SUMS"
fi
if [ "$signature" = yes ]; then
    # docs/releasing.md asks for cosign 3.1.3 or newer: a 3.x before it can be made to pass a bundle without checking
    # its identity (GHSA-fx35-mq7g-6g98), the check this script relies on. Asked as "new enough", so that a version
    # `[` cannot compare refuses too. The same lines as scripts/install.sh, after one of this script's own: with
    # `pipefail`, a cosign whose `version` fails would end the script at the assignment below, with no message.
    cosign version > /dev/null 2>&1 \
        || die "could not read the version of cosign (\`cosign version\` failed): install cosign 3.1.3 or newer, or run again with --no-signature"
    cosign="$(cosign version 2>&1 | sed -n 's/^GitVersion: *v\{0,1\}\([0-9]\{1,6\}\)\.\([0-9]\{1,6\}\)\.\([0-9]\{1,6\}\).*$/\1.\2.\3/p' | head -n 1)"
    [ -n "$cosign" ] || die "could not read the version of cosign (\`cosign version\`): install cosign 3.1.3 or newer, or run again with --no-signature"
    major="${cosign%%.*}"
    minor="${cosign#*.}"
    patch="${minor#*.}"
    minor="${minor%%.*}"
    if [ "$major" -gt 3 ] || { [ "$major" -eq 3 ] && { [ "$minor" -gt 1 ] || { [ "$minor" -eq 1 ] && [ "$patch" -ge 3 ]; }; }; }; then
        :
    else
        die "cosign $cosign is older than the 3.1.3 docs/releasing.md asks for (a 3.x before it can pass a bundle without checking its identity, GHSA-fx35-mq7g-6g98): install cosign 3.1.3 or newer, or run again with --no-signature"
    fi
fi

# The copies beside the formulae's places, until they are moved there: removed with the scratch directory on any exit.
partial=()
scratch="$(mktemp -d)" || die "could not make a scratch directory"
trap 'rm -rf "$scratch"; [ "${#partial[@]}" -eq 0 ] || rm -f "${partial[@]}"' EXIT
trap 'exit 1' HUP INT TERM

url="$REPOSITORY/releases/download/$tag"
say "the formulae of $tag, from $url"
fetch "$url/SHA256SUMS" "$scratch/SHA256SUMS"

identity="$REPOSITORY/.github/workflows/release.yml@refs/tags/$tag"
if [ "$signature" = yes ]; then
    fetch "$url/SHA256SUMS.sigstore.json" "$scratch/SHA256SUMS.sigstore.json"
    if ! said="$(cd "$scratch" && cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
        --certificate-identity "$identity" \
        --certificate-oidc-issuer "$ISSUER" 2>&1)"; then
        die "the signature of SHA256SUMS does not verify for $identity, so no formula is written: $said"
    fi
    say "SHA256SUMS is signed by $identity"
else
    say "the signature is not checked (--no-signature): the formulae rest on the download of SHA256SUMS alone"
fi

# Both formulae whole, before either is put in the tap.
names=()
for entry in "${FORMULAE[@]}"; do
    binary="${entry%%|*}"
    rest="${entry#*|}"
    formula "$binary" "${rest%%|*}" "${rest#*|}" > "$scratch/$binary.rb"
    names+=("$binary")
done

mkdir -p "$tap/Formula" || die "could not make the directory $tap/Formula"
for binary in "${names[@]}"; do
    partial+=("$tap/Formula/.$binary.rb.$$")
    cp "$scratch/$binary.rb" "$tap/Formula/.$binary.rb.$$" || die "could not write into $tap/Formula"
done
for binary in "${names[@]}"; do
    mv -f "$tap/Formula/.$binary.rb.$$" "$tap/Formula/$binary.rb" || die "could not put $binary.rb at $tap/Formula"
    say "wrote $tap/Formula/$binary.rb"
done
partial=()
