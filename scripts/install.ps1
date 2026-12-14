<#
.SYNOPSIS
Installs persia, the Persia DB command line, on Windows from the prebuilt archive of a GitHub Release (ROADMAP 10.5.7).

.DESCRIPTION
Fetch it from main, read it, then run it:

    Invoke-WebRequest -UseBasicParsing -OutFile install.ps1 https://raw.githubusercontent.com/tomiok/persiaDB/main/scripts/install.ps1
    powershell -NoProfile -ExecutionPolicy Bypass -File .\install.ps1 [-Version X.Y.Z] [-To <dir>] [-NoSignature]

On a Windows whose PowerShell 5.1 offers no TLS 1.2 by default (older .NET), run
`[Net.ServicePointManager]::SecurityProtocol = 'Tls12'` first: GitHub accepts nothing older. The script asks for
TLS 1.2 itself.

What it does, in this order, and it stops at the first step that fails, with nothing installed:

1. Reads the architecture (PROCESSOR_ARCHITEW6432, else PROCESSOR_ARCHITECTURE) and picks the archive of that target:
   x86_64 Windows. On another (64-bit Arm, 32-bit x86), or on a system that is not Windows, there is no archive for
   it: it says so and exits non-zero. (On Linux and macOS, scripts/install.sh installs; elsewhere, build from source:
   `cargo install persia-cli`, with `--version X.Y.Z` for a pre-release.) On 64-bit Arm, a PowerShell that runs as
   x86_64 under emulation reads AMD64: it installs the x86_64 build, which runs under the same emulation.
2. Downloads, over HTTPS, the archive `persia-vX.Y.Z-x86_64-pc-windows-msvc.zip`, the release's checksum file
   `SHA256SUMS` and the signature of that file, `SHA256SUMS.sigstore.json`, into a directory of its own.
3. Checks the signature with cosign, with the command docs/releasing.md ("Verifying a download") gives a user:
   `SHA256SUMS` was signed by the release workflow of the repository, run on the tag `vX.Y.Z`. Without cosign on the
   PATH, with one older than 3.1.3 (GHSA-fx35-mq7g-6g98), or with one whose version it cannot read, it stops before
   any download, unless -NoSignature says to go on without that check, which it then reports.
4. Checks the archive against its line in `SHA256SUMS` before anything is unpacked, and stops on a mismatch.
5. Unpacks the archive, runs the binary once (`persia --version` must print `persia X.Y.Z`), and only then puts it in
   the directory, copied beside its place and moved there: a binary already there is replaced, never left half
   written. It does not change the PATH: it says when the directory is not on it.

The same contract as scripts/install.sh, which docs/releasing.md ("The install script") describes. For Windows
PowerShell 5.1 and PowerShell 7. `cargo test -p xtask` (xtask/src/repo_checks/install_ps1.rs) holds its names to the
archives scripts/dist.sh writes and its cosign command to docs/releasing.md, and runs it with stand-ins for the
downloads and for cosign; `scripts/powershell.sh` lints it with PSScriptAnalyzer; CI's `install` job runs it against
the newest Release on Windows.

.PARAMETER Version
The release to install (`v` before it is allowed); default: the newest Release of the repository, a pre-release
included.

.PARAMETER To
Where persia.exe goes; default: $env:PERSIA_INSTALL_DIR, or else ~\.local\bin.

.PARAMETER NoSignature
Install without checking the release's signature, when cosign is not installed; the same as PERSIA_NO_SIGNATURE=1.
The checksum is checked all the same.
#>
#Requires -Version 5.1
[CmdletBinding()]
param(
    [string] $Version,
    [string] $To,
    [switch] $NoSignature
)

Set-StrictMode -Version 3.0
$ErrorActionPreference = 'Stop'
# Without this, Windows PowerShell 5.1 draws a progress bar for each download, which slows it down many times over.
$ProgressPreference = 'SilentlyContinue'

$Repository = 'https://github.com/tomiok/persiaDB'
$Api = 'https://api.github.com/repos/tomiok/persiaDB/releases'
$Issuer = 'https://token.actions.githubusercontent.com'
$Target = 'x86_64-pc-windows-msvc'
$FromSource = 'build from source with `cargo install persia-cli` (with --version X.Y.Z for a pre-release)'

function Exit-Install([string] $Message) {
    [Console]::Error.WriteLine("install.ps1: $Message")
    exit 1
}

function Show-Step([string] $Message) {
    Write-Host "install.ps1: $Message"
}

# Downloads the address $Url into the file $File. Windows PowerShell 5.1 may not offer TLS 1.2 unless asked (see below).
# The addresses are HTTPS; what vouches for the files is not the transport but the signature and the checksum.
function Save-Url([string] $Url, [string] $File) {
    try {
        Invoke-WebRequest -UseBasicParsing -Uri $Url -OutFile $File
    } catch {
        Exit-Install "could not download ${Url}: $($_.Exception.Message)"
    }
}

# Runs a program and gives its exit code and its output, standard error included, as text. Windows PowerShell 5.1
# turns a line on standard error into an error, which $ErrorActionPreference = 'Stop' would make fatal.
function Invoke-Program([string] $Program, [string[]] $Arguments) {
    $saved = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $said = & $Program @Arguments 2>&1 | ForEach-Object { "$_" }
        $code = $LASTEXITCODE
    } catch {
        $said = $_.Exception.Message
        $code = 1
    } finally {
        $ErrorActionPreference = $saved
    }
    [pscustomobject] @{ Code = $code; Said = ($said -join "`n").Trim() }
}

if ($env:OS -ne 'Windows_NT') {
    Exit-Install "this script installs the .zip of Windows: on Linux and macOS, run scripts/install.sh; elsewhere, $FromSource"
}
# The machine's, not this process's: a 32-bit PowerShell on x86_64 Windows reads x86 in PROCESSOR_ARCHITECTURE. A
# PowerShell emulated as x86_64 on 64-bit Arm reads AMD64 in both, and gets the x86_64 build, which runs emulated too.
$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) {
    $arch = $env:PROCESSOR_ARCHITECTURE
}
if ($arch -ne 'AMD64') {
    Exit-Install "no archive is built for Windows on the architecture ${arch}: $FromSource"
}

if (-not $To) {
    $To = $env:PERSIA_INSTALL_DIR
}
if (-not $To) {
    if (-not $HOME) {
        Exit-Install 'no -To <dir> and no home directory: say where persia goes'
    }
    $To = Join-Path (Join-Path $HOME '.local') 'bin'
}
$signature = -not ($NoSignature -or ($env:PERSIA_NO_SIGNATURE -and $env:PERSIA_NO_SIGNATURE -ne '0'))

if ($signature) {
    $cosign = Get-Command -Name cosign -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
    if (-not $cosign) {
        Exit-Install ("cosign is not installed, so the release's signature cannot be checked: install cosign " +
            '(https://docs.sigstore.dev/cosign/system_config/installation/), or run again with -NoSignature to ' +
            'install with the checksum alone')
    }
    # docs/releasing.md asks for cosign 3.1.3 or newer: a 3.x before it can be made to pass a bundle without checking
    # its identity (GHSA-fx35-mq7g-6g98), the check this script relies on. Asked as "new enough", so that a version it
    # cannot read refuses too.
    $ran = Invoke-Program $cosign.Source @('version')
    $found = [regex]::Match($ran.Said, '(?m)^GitVersion:\s*v?(\d{1,6})\.(\d{1,6})\.(\d{1,6})')
    if (-not $found.Success) {
        Exit-Install ('could not read the version of cosign (`cosign version`): install cosign 3.1.3 or newer, or ' +
            'run again with -NoSignature to install with the checksum alone')
    }
    $cosignVersion = [version] ('{0}.{1}.{2}' -f $found.Groups[1].Value, $found.Groups[2].Value, $found.Groups[3].Value)
    if ($cosignVersion -lt [version] '3.1.3') {
        Exit-Install ("cosign $cosignVersion is older than the 3.1.3 docs/releasing.md asks for (a 3.x before it " +
            'can pass a bundle without checking its identity, GHSA-fx35-mq7g-6g98): install cosign 3.1.3 or newer, ' +
            'or run again with -NoSignature to install with the checksum alone')
    }
}

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor
        [Net.SecurityProtocolType]::Tls12
} catch {
    Show-Step "could not ask for TLS 1.2: $($_.Exception.Message)"
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ('persia-install-' + [guid]::NewGuid().ToString('N'))
# The copy beside the binary's place, until it is moved there: removed with the scratch directory on any exit.
$partial = $null
try {
    New-Item -ItemType Directory -Path $scratch | Out-Null

    $asked = $Version
    $Version = "$Version" -creplace '^v', ''
    if ($PSBoundParameters.ContainsKey('Version') -and -not $Version) {
        Exit-Install "not a version: $asked"
    }
    if (-not $Version) {
        # The newest Release, a pre-release included (GitHub's `releases/latest` leaves pre-releases out): the first
        # of the list, newest first.
        $list = Join-Path $scratch 'releases.json'
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "${Api}?per_page=1" -OutFile $list
        } catch {
            Exit-Install "could not ask GitHub for the newest release (${Api}): name one with -Version X.Y.Z"
        }
        $tag = $null
        try {
            # Windows PowerShell 5.1's ConvertFrom-Json passes an array on as one object: the script block's output
            # spreads it, in both PowerShells.
            $releases = @(Get-Content -Raw -LiteralPath $list | ConvertFrom-Json | ForEach-Object { $_ })
            if ($releases.Count -gt 0 -and $releases[0].PSObject.Properties['tag_name']) {
                $tag = [string] $releases[0].tag_name
            }
        } catch {
            $tag = $null
        }
        if (-not $tag -or -not $tag.StartsWith('v')) {
            Exit-Install "$Api names no release"
        }
        $Version = $tag.Substring(1)
    }
    if ($Version -cnotmatch '^[0-9A-Za-z.-]+\z' -or $Version.StartsWith('.') -or $Version.Contains('..') -or
        $Version -notlike '[0-9]*.[0-9]*.[0-9]*') {
        Exit-Install "not a version: $Version"
    }

    $tag = "v$Version"
    $stem = "persia-$tag-$Target"
    $archive = "$stem.zip"
    $url = "$Repository/releases/download/$tag"
    Show-Step "persia $Version for $Target, from $url"
    Save-Url "$url/$archive" (Join-Path $scratch $archive)
    Save-Url "$url/SHA256SUMS" (Join-Path $scratch 'SHA256SUMS')

    $identity = "$Repository/.github/workflows/release.yml@refs/tags/$tag"
    if ($signature) {
        Save-Url "$url/SHA256SUMS.sigstore.json" (Join-Path $scratch 'SHA256SUMS.sigstore.json')
        Push-Location -LiteralPath $scratch
        try {
            $ran = Invoke-Program $cosign.Source @('verify-blob', 'SHA256SUMS', '--bundle', 'SHA256SUMS.sigstore.json',
                '--certificate-identity', $identity, '--certificate-oidc-issuer', $Issuer)
        } finally {
            Pop-Location
        }
        if ($ran.Code -ne 0) {
            Exit-Install "the signature of SHA256SUMS does not verify for $identity, so nothing is installed: $($ran.Said)"
        }
        Show-Step "SHA256SUMS is signed by $identity"
    } else {
        Show-Step 'the signature is not checked (-NoSignature): only the checksum vouches for the download'
    }

    # The archive's own line, `<sha256>  <name>`: exactly one.
    $pattern = '^([0-9a-f]{64})  ' + [regex]::Escape($archive) + '$'
    $lines = @(Get-Content -LiteralPath (Join-Path $scratch 'SHA256SUMS') | Where-Object { $_ -cmatch $pattern })
    if ($lines.Count -eq 0) {
        Exit-Install "SHA256SUMS of $tag has no line for $archive"
    }
    if ($lines.Count -gt 1) {
        Exit-Install "SHA256SUMS of $tag has more than one line for $archive"
    }
    $want = ([regex]::Match($lines[0], $pattern)).Groups[1].Value
    $got = (Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $scratch $archive)).Hash.ToLowerInvariant()
    if ($got -cne $want) {
        Exit-Install "$archive does not match SHA256SUMS (its SHA-256 is $got, the file lists $want): nothing is installed"
    }
    Show-Step "$archive matches SHA256SUMS"

    $unpacked = Join-Path $scratch 'unpacked'
    try {
        Expand-Archive -LiteralPath (Join-Path $scratch $archive) -DestinationPath $unpacked
    } catch {
        Exit-Install "could not unpack ${archive}: $($_.Exception.Message)"
    }
    $binary = Join-Path (Join-Path $unpacked $stem) 'persia.exe'
    if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) {
        Exit-Install "$archive holds no $stem/persia.exe"
    }
    $ran = Invoke-Program $binary @('--version')
    if ($ran.Code -ne 0) {
        Exit-Install "$stem/persia.exe --version failed: $($ran.Said)"
    }
    if ($ran.Said -cne "persia $Version") {
        Exit-Install "$stem/persia.exe --version printed ``$($ran.Said)``, not ``persia $Version``"
    }
    $said = $ran.Said

    try {
        New-Item -ItemType Directory -Force -Path $To | Out-Null
    } catch {
        Exit-Install "could not make the directory ${To}: $($_.Exception.Message)"
    }
    $To = (Resolve-Path -LiteralPath $To).ProviderPath
    $installed = Join-Path $To 'persia.exe'
    # Copied beside its place and moved there in one step (File.Replace when one is there already).
    $partial = Join-Path $To ".persia.$PID.exe"
    try {
        Copy-Item -LiteralPath $binary -Destination $partial
    } catch {
        Exit-Install "could not write into ${To}: $($_.Exception.Message)"
    }
    try {
        if (Test-Path -LiteralPath $installed) {
            [IO.File]::Replace($partial, $installed, [NullString]::Value)
        } else {
            [IO.File]::Move($partial, $installed)
        }
    } catch {
        Exit-Install "could not put persia at ${installed}: $($_.Exception.Message)"
    }
    $partial = $null
    Show-Step "installed $installed ($said)"
    $onPath = @($env:PATH -split [IO.Path]::PathSeparator | Where-Object { $_ } |
        Where-Object { $_.TrimEnd('\', '/') -eq $To.TrimEnd('\', '/') })
    if ($onPath.Count -eq 0) {
        Show-Step "$To is not on your PATH: add it, or run $installed"
    }
} finally {
    if ($partial) {
        Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue
    }
    Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
