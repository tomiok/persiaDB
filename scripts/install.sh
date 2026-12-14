#!/bin/sh
# Installs `persia`, the Persia DB command line, from the prebuilt archive of a GitHub Release (ROADMAP 10.5.7).
#
#   curl --proto '=https' --tlsv1.2 -fsSLO https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.sh
#   sh install.sh [--version X.Y.Z] [--to <dir>] [--no-signature]
#
#   --version X.Y.Z   the release to install (`v` before it is allowed); default: the newest Release of the
#                     repository, a pre-release included
#   --to <dir>        where `persia` goes; default: $PERSIA_INSTALL_DIR, or else $HOME/.local/bin
#   --no-signature    install without checking the release's signature, when cosign is not installed; the same as
#                     PERSIA_NO_SIGNATURE=1. The checksum is checked all the same
#
# What it does, in this order, and it stops at the first step that fails, with nothing installed:
#
# 1. Reads the operating system and the architecture (`uname -s`, `uname -m`) and picks the archive of that target:
#    Linux with glibc and macOS, on x86_64 and on 64-bit Arm. On any other there is no archive: it says so and exits
#    non-zero. (Windows has a `.zip` of its own, which this script does not install; on Linux with musl, or anywhere
#    else, build from source: `cargo install persia-cli`, with `--version X.Y.Z` for a pre-release.)
# 2. Downloads, with curl over HTTPS only, the archive `persia-vX.Y.Z-<target>.tar.gz`, the release's checksum file
#    `SHA256SUMS` and the signature of that file, `SHA256SUMS.sigstore.json`, into a directory of its own.
# 3. Checks the signature with cosign, with the command docs/releasing.md ("Verifying a download") gives a user:
#    `SHA256SUMS` was signed by the release workflow of the repository, run on the tag `vX.Y.Z`. Without cosign on the
#    PATH, with one older than 3.1.3 (GHSA-fx35-mq7g-6g98), or with one whose version it cannot read, it stops before
#    any download, unless `--no-signature` says to go on without that check, which it then reports.
# 4. Checks the archive against its line in `SHA256SUMS` before anything is unpacked, and stops on a mismatch.
# 5. Unpacks the archive, runs the binary once (`persia --version` must print `persia X.Y.Z`), and only then moves it
#    into the directory in one step: a binary already there is replaced, never left half written.
#
# A POSIX sh script: it needs curl, tar, mktemp, and sha256sum or shasum, which Linux and macOS have; cosign for the
# signature. `cargo test -p xtask` (xtask/src/repo_checks/install.rs) holds its names to the archives scripts/dist.sh
# writes and its cosign command to docs/releasing.md, and runs it with stand-ins for curl, uname, ldd and cosign; CI's
# `install` job runs it against the newest Release on Linux and macOS.
set -eu

REPOSITORY=https://github.com/tomiok/persiaDB
API=https://api.github.com/repos/tomiok/persiaDB/releases
ISSUER=https://token.actions.githubusercontent.com

die() {
    echo "install.sh: $*" >&2
    exit 1
}

say() {
    echo "install.sh: $*"
}

USAGE="usage: sh install.sh [--version X.Y.Z] [--to <dir>] [--no-signature]"

usage() {
    echo "$USAGE" >&2
    exit 2
}

# The target of this machine's archive, from `uname -s` and `uname -m`; none where no archive is built.
target() {
    os="$(uname -s)"
    arch="$(uname -m)"
    case "$os" in
        Linux)
            # The Linux archives link glibc: on a musl system (Alpine) their binary would not start.
            case "$(ldd --version 2>&1 || true)" in
                *musl*) die "no archive is built for Linux with the musl C library: build from source with \`cargo install persia-cli\` (with --version X.Y.Z for a pre-release)" ;;
            esac
            os=unknown-linux-gnu
            ;;
        Darwin) os=apple-darwin ;;
        MINGW* | MSYS* | CYGWIN* | Windows_NT)
            die "this script installs the .tar.gz archives of Linux and macOS: on Windows, download the Release's .zip and check it as docs/releasing.md (\"Verifying a download\") says, or build from source with \`cargo install persia-cli\` (with --version X.Y.Z for a pre-release)"
            ;;
        *) die "no archive is built for the operating system $os: build from source with \`cargo install persia-cli\` (with --version X.Y.Z for a pre-release)" ;;
    esac
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        aarch64 | arm64) arch=aarch64 ;;
        *) die "no archive is built for the architecture $arch: build from source with \`cargo install persia-cli\` (with --version X.Y.Z for a pre-release)" ;;
    esac
    echo "$arch-$os"
}

# Downloads the address $1 into the file $2, over HTTPS only.
fetch() {
    curl --proto '=https' --tlsv1.2 -fsSL -o "$2" "$1" || die "could not download $1"
}

# `sha256sum`, or `shasum -a 256` where there is none (macOS): the SHA-256 of the file $1, alone.
sha256() {
    if command -v sha256sum > /dev/null 2>&1; then
        hashed="$(sha256sum "$1")" || die "sha256sum could not read $1"
    elif command -v shasum > /dev/null 2>&1; then
        hashed="$(shasum -a 256 "$1")" || die "shasum could not read $1"
    else
        die "neither sha256sum nor shasum is installed: the download cannot be checked"
    fi
    echo "${hashed%% *}"
}

version=
to="${PERSIA_INSTALL_DIR:-}"
signature=yes
case "${PERSIA_NO_SIGNATURE:-}" in
    "" | 0) ;;
    *) signature=no ;;
esac
while [ "$#" -gt 0 ]; do
    case "$1" in
        --version)
            [ "$#" -ge 2 ] || usage
            [ -n "${2#v}" ] || die "not a version: $2"
            version="${2#v}"
            shift 2
            ;;
        --to)
            [ "$#" -ge 2 ] || usage
            to="$2"
            shift 2
            ;;
        --no-signature)
            signature=no
            shift
            ;;
        -h | --help)
            echo "$USAGE"
            exit 0
            ;;
        *)
            echo "install.sh: unknown argument: $1" >&2
            usage
            ;;
    esac
done
if [ -z "$to" ]; then
    [ -n "${HOME:-}" ] || die "no --to <dir> and no HOME: say where persia goes"
    to="$HOME/.local/bin"
fi

target="$(target)"
command -v curl > /dev/null 2>&1 || die "curl is not installed: it downloads the release"
if [ "$signature" = yes ] && ! command -v cosign > /dev/null 2>&1; then
    die "cosign is not installed, so the release's signature cannot be checked: install cosign \
(https://docs.sigstore.dev/cosign/system_config/installation/), or run again with --no-signature to install with \
the checksum alone"
fi
if [ "$signature" = yes ]; then
    # docs/releasing.md asks for cosign 3.1.3 or newer: a 3.x before it can be made to pass a bundle without checking
    # its identity (GHSA-fx35-mq7g-6g98), the check this script relies on. Asked as "new enough", so that a version
    # `[` cannot compare refuses too.
    cosign="$(cosign version 2>&1 | sed -n 's/^GitVersion: *v\{0,1\}\([0-9]\{1,6\}\)\.\([0-9]\{1,6\}\)\.\([0-9]\{1,6\}\).*$/\1.\2.\3/p' | head -n 1)"
    [ -n "$cosign" ] || die "could not read the version of cosign (\`cosign version\`): install cosign 3.1.3 or newer, or run again with --no-signature to install with the checksum alone"
    major="${cosign%%.*}"
    minor="${cosign#*.}"
    patch="${minor#*.}"
    minor="${minor%%.*}"
    if [ "$major" -gt 3 ] || { [ "$major" -eq 3 ] && { [ "$minor" -gt 1 ] || { [ "$minor" -eq 1 ] && [ "$patch" -ge 3 ]; }; }; }; then
        :
    else
        die "cosign $cosign is older than the 3.1.3 docs/releasing.md asks for (a 3.x before it can pass a bundle without checking its identity, GHSA-fx35-mq7g-6g98): install cosign 3.1.3 or newer, or run again with --no-signature to install with the checksum alone"
    fi
fi

# The copy beside the binary's place, until it is moved there: removed with the scratch directory on any exit.
partial=
scratch="$(mktemp -d)" || die "could not make a scratch directory"
trap 'rm -rf "$scratch"; [ -z "$partial" ] || rm -f "$partial"' EXIT
trap 'exit 1' HUP INT TERM

if [ -z "$version" ]; then
    # The newest Release, a pre-release included (GitHub's `releases/latest` leaves pre-releases out): the first of
    # the list, newest first.
    curl --proto '=https' --tlsv1.2 -fsSL -o "$scratch/releases.json" "$API?per_page=1" \
        || die "could not ask GitHub for the newest release ($API): name one with --version X.Y.Z"
    # One field a line, whether the answer is indented or not; a `"` inside a string is escaped, so no text of a
    # release's notes reads as the field.
    version="$(tr ',' '\n' < "$scratch/releases.json" | sed -n 's/^[{[ ]*"tag_name": *"v\([^"]*\)".*$/\1/p' | head -n 1)"
    [ -n "$version" ] || die "$API names no release"
fi
case "$version" in
    "" | *[!0-9A-Za-z.-]* | .* | *..*) die "not a version: $version" ;;
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) die "not a version: $version" ;;
esac

tag="v$version"
stem="persia-$tag-$target"
archive="$stem.tar.gz"
url="$REPOSITORY/releases/download/$tag"
say "persia $version for $target, from $url"
fetch "$url/$archive" "$scratch/$archive"
fetch "$url/SHA256SUMS" "$scratch/SHA256SUMS"

identity="$REPOSITORY/.github/workflows/release.yml@refs/tags/$tag"
if [ "$signature" = yes ]; then
    fetch "$url/SHA256SUMS.sigstore.json" "$scratch/SHA256SUMS.sigstore.json"
    if ! said="$(cd "$scratch" && cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
        --certificate-identity "$identity" \
        --certificate-oidc-issuer "$ISSUER" 2>&1)"; then
        die "the signature of SHA256SUMS does not verify for $identity, so nothing is installed: $said"
    fi
    say "SHA256SUMS is signed by $identity"
else
    say "the signature is not checked (--no-signature): only the checksum vouches for the download"
fi

# The archive's own line, `<sha256>  <name>`: exactly one.
pattern="$(echo "$archive" | sed 's/[.]/\\./g')"
want="$(sed -n "s/^\([0-9a-f]\{64\}\)  $pattern\$/\1/p" "$scratch/SHA256SUMS")"
case "$want" in
    "") die "SHA256SUMS of $tag has no line for $archive" ;;
    *"
"*) die "SHA256SUMS of $tag has more than one line for $archive" ;;
esac
got="$(sha256 "$scratch/$archive")"
[ "$got" = "$want" ] \
    || die "$archive does not match SHA256SUMS (its SHA-256 is $got, the file lists $want): nothing is installed"
say "$archive matches SHA256SUMS"

mkdir "$scratch/unpacked"
tar -xzf "$scratch/$archive" -C "$scratch/unpacked" || die "could not unpack $archive"
binary="$scratch/unpacked/$stem/persia"
[ -f "$binary" ] && [ -x "$binary" ] || die "$archive holds no executable $stem/persia"
said="$("$binary" --version 2>&1)" || die "$stem/persia --version failed: $said"
[ "$said" = "persia $version" ] || die "$stem/persia --version printed \`$said\`, not \`persia $version\`"

mkdir -p "$to" || die "could not make the directory $to"
# Copied beside its place and moved there in one step.
partial="$to/.persia.$$"
cp "$binary" "$partial" || die "could not write into $to"
chmod 755 "$partial" || die "could not make $partial executable"
mv -f "$partial" "$to/persia" || die "could not put persia at $to/persia"
partial=
say "installed $to/persia ($said)"
case ":${PATH:-}:" in
    *":$to:"*) ;;
    *) say "$to is not on your PATH: add it, or run $to/persia" ;;
esac
