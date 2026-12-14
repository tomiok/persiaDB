#!/usr/bin/env bash
# PowerShell for the repository's PowerShell scripts (ROADMAP 10.5.7): the lint of `scripts/*.ps1` with
# PSScriptAnalyzer, and the `pwsh` the tests of `scripts/install.ps1` run it with. CI's lint job and `just lint` (so
# `just check`) run this file with no argument; the tests of `cargo test -p xtask` (xtask/src/repo_checks/install_ps1.rs)
# run it with `tool`.
#
#   scripts/powershell.sh           the lint, then the seeded check, as below
#   scripts/powershell.sh tool      download the pinned PowerShell and PSScriptAnalyzer into target/tools (or
#                                   $LINT_TOOLS), each checked against its SHA-256, unpack them and print the path of
#                                   `pwsh`
#   scripts/powershell.sh lint      PSScriptAnalyzer on scripts/*.ps1, with every rule of its default set: a finding
#                                   of any severity fails
#   scripts/powershell.sh seeded    PSScriptAnalyzer fails when it should: a copy of each script with an
#                                   `Invoke-Expression` added fails with PSAvoidUsingInvokeExpression
#
# Both tools are downloads pinned here by version and SHA-256, as scripts/lint.sh pins shellcheck and actionlint, and
# for the same reason: the runner images carry a PowerShell and a PSScriptAnalyzer that change with the image, a
# developer's machine may have neither, and a finding should not depend on which machine looked. PowerShell is the
# release archive of its own repository for each of four machines; PSScriptAnalyzer is the `.nupkg` (a zip) of its
# release, the same bytes the PowerShell Gallery serves, unpacked with that PowerShell. Each file is downloaded once and
# kept under the tools directory, and every run checks its SHA-256 again; the two are unpacked once for each pair of
# pins (see `tool`). pwsh runs with its telemetry off (POWERSHELL_TELEMETRY_OPTOUT). A bash script, not a `cargo xtask`
# command (ADR-0003's amendment): it downloads two programs and runs them, and xtask has no HTTP client and no SHA-256.
# `cargo test -p xtask` (xtask/src/repo_checks/powershell.rs) holds the pins to their form and CI and the justfile to
# this file. Written for bash 3.2 (macOS); needs curl, tar, and sha256sum or shasum.
set -euo pipefail

# PowerShell, and for each machine (`uname -sm`) the part of its archive's name that names the machine and the
# archive's SHA-256: `<system> <machine>|<part>|<sha256>`: the digests GitHub's API gives for the release's assets,
# the same as its `hashes.sha256`, which the downloads matched (2026-12-14). PSScriptAnalyzer's is
# its asset's digest too, the SHA-256 of the package the PowerShell Gallery serves for that version.
PWSH_VERSION=7.7.1
PWSH_ARCHIVES=(
    'Linux x86_64|linux-x64|a65a8c81e51dbc4d4f492c737b0a0c635444107748bfb470b04819932dde79eb'
    'Linux aarch64|linux-arm64|e406d329edfec0a7c14b97acfce69c58365a4c709c8b682f1b4f71c0988d8ea1'
    'Darwin arm64|osx-arm64|3f52dfa9246041c054f5014f43662e0823c25ad4a0e61401c878ad15b7863e27'
    'Darwin x86_64|osx-x64|d81d48109194f69b072c2bb518d6adabb5d9b5e7e29df81f1356ab426fb84d90'
)
PSSA_VERSION=1.25.0
PSSA_SHA256=14e634c828eb98efb9f40b2918ba90f139ed5eccdf663a2a747736d996995d60

cd "$(dirname "$0")/.."

# PowerShell sends a report to Microsoft when it starts, unless told not to.
export POWERSHELL_TELEMETRY_OPTOUT=1

die() {
    echo "powershell: $*" >&2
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

# Puts the file $1 of the tools directory there, downloaded from $2 unless a copy with the SHA-256 $3 is there
# already, and checked against that number. Into a file of this run's own first, moved to its name once it is the
# pinned one: two runs that download at once do not write into, or remove, each other's file.
download() {
    local name="$1" url="$2" sum="$3" part
    if [ -f "$TOOLS/$name" ] && matches "$TOOLS/$name" "$sum"; then
        return
    fi
    command -v curl > /dev/null || die "curl is not installed: it downloads $url"
    part="$(mktemp "$TOOLS/$name.XXXXXX")" || die "could not make a file beside $TOOLS/$name"
    if ! curl --proto '=https' --tlsv1.2 -fsSL --retry 3 -o "$part" "$url"; then
        rm -f "$part"
        die "could not download $url"
    fi
    if ! matches "$part" "$sum"; then
        rm -f "$part"
        die "$url is not the file with SHA-256 $sum"
    fi
    mv -f "$part" "$TOOLS/$name"
}

# Installs PowerShell and PSScriptAnalyzer under the tools directory and sets PWSH to `pwsh` and PSSA to the
# module's manifest.
tool() {
    local machine entry part sum archive dir fresh said nupkg stamp
    TOOLS="${LINT_TOOLS:-target/tools}"
    mkdir -p "$TOOLS"
    machine="$(uname -sm)"
    part=
    for entry in "${PWSH_ARCHIVES[@]}"; do
        if [ "${entry%%|*}" = "$machine" ]; then
            entry="${entry#*|}"
            part="${entry%%|*}"
            sum="${entry#*|}"
        fi
    done
    [ -n "$part" ] \
        || die "no PowerShell is pinned for this machine ($machine): scripts/powershell.sh runs on Linux and macOS, x86_64 and 64-bit Arm"
    archive="powershell-$PWSH_VERSION-$part.tar.gz"
    download "$archive" "https://github.com/PowerShell/PowerShell/releases/download/v$PWSH_VERSION/$archive" "$sum"
    nupkg="PSScriptAnalyzer.$PSSA_VERSION.nupkg"
    download "$nupkg" "https://github.com/PowerShell/PSScriptAnalyzer/releases/download/$PSSA_VERSION/$nupkg" \
        "$PSSA_SHA256"
    # Unpacked once for these two pins (about 460 MB), into a directory named by their versions whose stamp, written
    # last, names the two SHA-256 it was unpacked from: a directory without that stamp is unpacked afresh beside its
    # place and moved there. Two runs that unpack at once each make their own; the first move wins and the other is
    # removed. Every run still checks both downloads against their SHA-256 above.
    dir="$TOOLS/pwsh-$PWSH_VERSION-pssa-$PSSA_VERSION"
    stamp="$sum $PSSA_SHA256"
    if ! [ -f "$dir/.pinned" ] || [ "$(cat "$dir/.pinned")" != "$stamp" ]; then
        fresh="$(mktemp -d "$dir.XXXXXX")" || die "could not make a directory beside $dir"
        if ! tar -xzf "$TOOLS/$archive" -C "$fresh/"; then
            rm -rf "$fresh"
            die "could not unpack $TOOLS/$archive"
        fi
        if ! [ -x "$fresh/pwsh" ]; then
            rm -rf "$fresh"
            die "$TOOLS/$archive holds no executable pwsh"
        fi
        if ! said="$("$fresh/pwsh" -NoLogo -NoProfile -NonInteractive -Version 2>&1)"; then
            rm -rf "$fresh"
            die "pwsh of $TOOLS/$archive -Version failed: $said"
        fi
        if [ "$said" != "PowerShell $PWSH_VERSION" ]; then
            rm -rf "$fresh"
            die "pwsh of $TOOLS/$archive is not PowerShell $PWSH_VERSION: $said"
        fi
        # The package is a zip: unpacked by the PowerShell just checked, whose .NET reads zip files.
        # shellcheck disable=SC2016 # the command is PowerShell, read by pwsh, not expanded here
        if ! said="$(PSSA_FROM="$TOOLS/$nupkg" PSSA_TO="$fresh/PSScriptAnalyzer" "$fresh/pwsh" -NoLogo -NoProfile \
            -NonInteractive -Command '$ErrorActionPreference = "Stop"
                [System.IO.Compression.ZipFile]::ExtractToDirectory($env:PSSA_FROM, $env:PSSA_TO)
                (Import-PowerShellDataFile (Join-Path $env:PSSA_TO "PSScriptAnalyzer.psd1")).ModuleVersion' 2>&1)"; then
            rm -rf "$fresh"
            die "could not unpack $TOOLS/$nupkg: $said"
        fi
        if [ "$said" != "$PSSA_VERSION" ]; then
            rm -rf "$fresh"
            die "$TOOLS/$nupkg is not PSScriptAnalyzer $PSSA_VERSION: $said"
        fi
        printf '%s\n' "$stamp" > "$fresh/.pinned" || die "could not write $fresh/.pinned"
        # A directory there without the stamp (an unpack cut short) is moved aside first.
        if [ -d "$dir" ] && ! [ -f "$dir/.pinned" ]; then
            mv "$dir" "$dir.old.$$" && rm -rf "$dir.old.$$"
        fi
        if [ -d "$dir" ]; then
            rm -rf "$fresh"
        elif ! mv "$fresh" "$dir"; then
            rm -rf "$fresh"
            die "could not put PowerShell at $dir"
        fi
        # Another run's directory appeared between the test and the move, which put this one inside it.
        rm -rf "${dir:?}/${fresh##*/}"
        [ "$(cat "$dir/.pinned" 2> /dev/null)" = "$stamp" ] \
            || die "$dir is not PowerShell $PWSH_VERSION and PSScriptAnalyzer $PSSA_VERSION from the pinned files"
    fi
    # Absolute: Import-Module looks a relative name up among the module directories.
    dir="$(cd "$dir" && pwd)" || die "could not read the directory $dir"
    PWSH="$dir/pwsh"
    PSSA="$dir/PSScriptAnalyzer/PSScriptAnalyzer.psd1"
}

# Runs PSScriptAnalyzer on the files given and prints each finding as `<file>:<line>:<column>: <rule> (<severity>):
# <message>`; fails when there is one. Every rule of the default set, every severity (a parse error included), and no
# settings file: `-Settings @{}`, as without it a PSScriptAnalyzerSettings.psd1 beside a script would choose the rules.
# The files go in a variable, one a line: words after `-Command` would be appended to its text, and so run as commands.
analyze() {
    local files
    files="$(printf '%s\n' "$@")"
    # shellcheck disable=SC2016 # the command is PowerShell, read by pwsh, not expanded here
    PSSA_MODULE="$PSSA" PSSA_FILES="$files" "$PWSH" -NoLogo -NoProfile -NonInteractive -Command '
        $ErrorActionPreference = "Stop"
        $PSStyle.OutputRendering = "PlainText"
        Import-Module $env:PSSA_MODULE
        $found = @(foreach ($file in ($env:PSSA_FILES -split "`n")) {
            if ($file) {
                Invoke-ScriptAnalyzer -Path $file -Settings @{} -Severity Information, Warning, Error, ParseError
            }
        })
        foreach ($f in $found) {
            "{0}:{1}:{2}: {3} ({4}): {5}" -f $f.ScriptPath, $f.Line, $f.Column, $f.RuleName, $f.Severity, $f.Message
        }
        if ($found.Count -gt 0) { exit 1 }'
}

lint() {
    local file
    for file in scripts/*.ps1; do
        [ -f "$file" ] || die "scripts/*.ps1 names no file"
    done
    analyze scripts/*.ps1 || die "PSScriptAnalyzer has findings in scripts/*.ps1 (above)"
    echo "powershell: PSScriptAnalyzer $PSSA_VERSION has no finding in: $(echo scripts/*.ps1)"
}

# What a green lint rests on: a copy of each script with an `Invoke-Expression` added fails with that rule's name.
seeded() {
    local file copy said
    # Not `local`: the EXIT trap reads it after this function has returned.
    scratch="$(mktemp -d)"
    trap 'rm -rf "$scratch"' EXIT
    for file in scripts/*.ps1; do
        copy="$scratch/${file##*/}"
        cp "$file" "$copy"
        # shellcheck disable=SC2016 # the line is PowerShell, written as it is
        printf '%s\n' 'Invoke-Expression $env:SEEDED' >> "$copy"
        if said="$(analyze "$copy" 2>&1)"; then
            die "a copy of $file with an Invoke-Expression added passes PSScriptAnalyzer"
        fi
        case "$said" in
            *PSAvoidUsingInvokeExpression*) ;;
            *) die "PSScriptAnalyzer fails on a copy of $file with an Invoke-Expression added, but not with PSAvoidUsingInvokeExpression: $said" ;;
        esac
    done
    echo "powershell: a script with a finding added fails"
}

case "${1:-}" in
    "")
        tool
        lint
        seeded
        ;;
    tool)
        tool
        printf '%s\n' "$PWSH"
        ;;
    lint)
        tool
        lint
        ;;
    seeded)
        tool
        seeded
        ;;
    *) die "usage: scripts/powershell.sh [tool | lint | seeded]" ;;
esac
