# ADR-0077: A release is ten archives, `SHA256SUMS` and a keyless Sigstore signature of each; a draft is checked before it is published

- Status: proposed
- Date: 2026-12-12
- Related: SPEC §17; ROADMAP 10.5.2, 10.5.3, 10.5.4, 10.5.5, 10.5.6, 10.5.7, 10.5.17, 10.5.23, 10.5.25, 10.5.26, 10.5.46,
  10.5.47, 10.5.48, 10.5.49, 11.5.3, 15.4.2; ADR-0003, ADR-0076

## Context

ROADMAP 10.5.3 (ADR-0076, its first amendment) left the ten archives of a release as artifacts of a workflow run:
nothing was published, the workflow's token only read, and a repository check failed any job that asked for more.
ROADMAP 10.5.4 asks for the GitHub Release: the archives, a `SHA256SUMS` file, a signature over it and over each
archive, the verifying commands in `docs/releasing.md`, and no signing secret in the repository.

What was looked at before the decision (2026-12-12):

- **A project key** (minisign, or `ssh-keygen -Y sign`) gives a small tool, an offline check and nothing in a public
  log. The workflow can sign with it only when the private half is somewhere the workflow reaches: a repository
  secret, or a cloud key store behind GitHub's OIDC. Either is a key to create, keep, rotate and lose.
- **Keyless Sigstore** (`cosign sign-blob`) signs with a certificate that lives ten minutes and names the workflow
  run GitHub vouches for. There is no key and no secret. Each signature is a certificate in a public certificate
  log and an entry in Sigstore's public transparency log (Rekor), for good: they name the repository, the workflow,
  the ref, the commit and the run.
- **GitHub artifact attestations** (`actions/attest`) are keyless too and write one log entry for a run, but they
  sign a statement that lists digests, not each file's bytes, and checking one without a GitHub login needs the
  bundle shipped beside the files.
- The repository has no secret today, and no release, draft or tag.

The maintainer chose (2026-12-12): keyless Sigstore with cosign; a dry run signs only when the pull request changes
how releases are signed; the Release is a draft that is checked before it is published; and the leaf stays open until
the first tag has run it.

## Decision

1. **A release is twenty-two files**: the ten archives of ADR-0076, `SHA256SUMS`, and `<file>.sigstore.json` for
   each of those eleven. `scripts/dist.sh assets` prints the list, and every command that reads a release directory
   fails on a missing or an extra file.
2. **`SHA256SUMS`** has one `<sha256>  <archive>` line for each archive, sorted by name: the format `sha256sum`
   and `shasum -a 256` write and check. It lists the archives only, not itself and not the signatures.
3. **The signatures are keyless.** `cosign sign-blob --yes --bundle <file>.sigstore.json <file>` in the workflow's
   `sign` job, with the identity token GitHub gives that job (`id-token: write`). A bundle holds the signature, the
   certificate and the log's proof. `SHA256SUMS` is signed, and so is each archive: one signature of the checksum
   file would vouch for all ten, and the leaf asks for each, so that a user with one archive and its bundle needs
   nothing else.
4. **The public material is an identity, in `docs/releasing.md`**: the release workflow of this repository on the
   release's tag, `https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/vX.Y.Z`, issued by
   `https://token.actions.githubusercontent.com`. The documented command names it whole, with `--certificate-identity`
   and never a pattern: a dry run signs as the same workflow on another ref. `scripts/dist.sh identity` builds the
   string from `repository` in `Cargo.toml` and the version, so on a tag the workflow checks the string a user is
   given and not one it read from its own run. Renaming the repository or the workflow file changes it for later
   releases.
5. **Every signing run checks what it signed, with the documented command** (`scripts/dist.sh verify-release`): the
   directory holds the twenty-two files, each archive matches `SHA256SUMS`, each of the eleven signatures verifies
   for the run's identity, and a copy of each archive with one byte changed fails its checksum and its signature, as
   a changed `SHA256SUMS` fails its signature. The checksum half (`verify-checksums`) runs on every run of the
   workflow, in the `archives` job, signing or not.
6. **Which runs sign** (`scripts/dist.sh signing`): a pushed version tag; a manual run on a branch; and a pull
   request of this repository that changes `.github/workflows/release.yml` or `scripts/dist.sh`. A manual run on a
   tag fails in the first job: GitHub would give it the tag's identity, and it would sign, as the release,
   archives that are not the release's. A pull request that changes only
   `Cargo.toml`, `Cargo.lock` or `rust-toolchain.toml` still builds, archives and checks the checksums, and signs
   nothing: a log entry cannot be taken back, and a dependency bump or a release PR does not change how a release
   is signed. A fork's pull request never signs (GitHub gives it no identity token, and the script says `false`
   before that is tried). A signing run leaves eleven certificates and eleven Rekor entries.
7. **Permissions.** The workflow's token reads (`contents: read`), and two jobs have one permission more: `sign`
   has `id-token: write`, and `release` has `contents: write` and the condition
   `github.event_name == 'push' && github.ref_type == 'tag'`. No job has both, no job has another permission, and
   no secret is used. Both jobs run actions of `actions/` only (checkout and the download of artifacts; `sign`
   also their upload), pinned to commit SHAs, and the script. `cargo test -p xtask`
   (`xtask/src/repo_checks/dist.rs`)
   holds the workflow to each of these, and compares the two jobs with their expected text, line for line, so that
   a step added to either is a change to the check too; it replaces ADR-0076's rule that no job writes.
8. **cosign is a pinned download**, not an action: `cosign-linux-amd64` of `COSIGN_VERSION` (3.1.6), checked against
   `COSIGN_SHA256` in the script (`scripts/dist.sh cosign-install`). The installer action would be a third-party
   action in the two jobs that hold a permission. Verifiers need cosign 3.1.3 or newer (GHSA-fx35-mq7g-6g98, a
   verification bypass, is fixed there).
9. **On a tag: draft, check, publish** (`scripts/dist.sh publish`, the `release` job). It stops when
   `gh release view vX.Y.Z` finds a Release or a draft of the tag, or fails with anything but gh's
   `release not found`, and then when the list of releases (`gh api`, drafts included for the job's token) holds
   the tag or cannot be had: gh's `release not found` also comes when its own question about drafts failed
   (amended for ROADMAP 10.5.26). Then
   `gh release create vX.Y.Z --verify-tag --draft` with the twenty-two files and the release notes
   (`--prerelease` for a version with a `-`), then `gh release download` of the draft, a byte comparison of each
   file with what was uploaded, the checks of item 5 on the download, and only then `gh release edit --draft=false`.
   A failure leaves a draft, which the maintainer deletes before the job is run again. Without a tag `publish`
   prints the commands and calls nothing.
10. **Release notes** are the version's section of `CHANGELOG.md` (`scripts/dist.sh notes`); a tag without one
    fails, in the workflow's first job, before anything is built or signed. GitHub takes 125 000 characters: a
    section is cut before the first entry or heading that starts past 100 000 bytes, and in any case before the
    line that would pass 120 000, with a last line that links the changelog at the tag. A dry run of a version
    with no section reads `[Unreleased]`. Every run reads the notes in its first job: the first signing dry run
    (49056447431) failed in the step that prints what a tag would publish, on the 200 000 bytes of `[Unreleased]`
    (a broken pipe at the cut), so its signed files were not kept; a tag would have met that only after it had
    signed.
11. **ROADMAP 10.5.4 stays open (`[~]`) until the first tag.** Its test names published checksums, and nothing is
    published until `v0.1.0-alpha` (ROADMAP 10.5.2).

## Consequences

- No key to keep, rotate or leak, and nothing to configure in the repository's settings. In exchange, verifying
  needs cosign (a download of 100 to 200 MB; no `apt` package on Ubuntu 24.04), which fetches Sigstore's
  trust root over the network when it has none cached.
- A signature says that the release workflow, as it is in the commit the tag points at, produced the bytes. It does
  not say who pushed the tag: anyone who can push a tag to the repository can make a release. Protecting `v*` tags
  with a ruleset, and GitHub's immutable releases, are repository settings for the maintainer (ROADMAP 10.5.23).
- Each pull request that changes the workflow or the script leaves eleven public log entries per run, for good,
  naming the pull request's merge ref and commit. A cancelled run can leave some of the eleven.
- Running the jobs of a tag's finished run again builds and signs again with the release's identity, and two
  builds do not give the same bytes (ROADMAP 10.5.18): signatures of archives that were never published would
  then verify with the documented command. The `release` job stops (the Release exists), so the published files
  do not change. Until the archives are reproducible, the files of the GitHub Release itself are what says which
  bytes are the release.
- The first release's notes will be cut: its section of the changelog is about 200 000 bytes today. What follows
  the cut (`### Format` among it) is in the changelog only; where the format notice of `v0.1.0-alpha` goes is
  ROADMAP 10.5.2's decision.
- **What no dry run shows.** The dry run 49056447431 showed items 1 to 6 on its own files. The printing half of 9
  and 10, the notes read in the first job, and the upload of the signed files as an artifact of the run (which the
  `release` job downloads) are first run by the dry run of this batch's last commit: PR #183 says what it showed.
  The `release` job has never run: its `contents: write` token, the draft, the download of a draft's files, the
  comparison, the publication, the `@refs/tags/vX.Y.Z` identity in a real certificate, notes from a version's own
  section, and a download verifying on a user's machine. The first tag is their first run. `cargo test -p xtask`
  runs the script's tag path with stand-ins for `cosign` and `gh`, which shows the script's own steps and stops, and
  nothing of what GitHub answers.
- For the leaves that follow: `cargo-binstall` (10.5.5) can name the `.sigstore.json` bundles and the identity
  (amended by 10.5.5: the table it added has no `signing` section, so binstall checks neither these signatures nor
  `SHA256SUMS`, and `docs/releasing.md` says so; cargo-binstall 1.30, of 2026-12-12, can check a Sigstore bundle
  against an identity and an issuer, older ones know minisign alone: a section for the newer ones is 10.5.31);
  the Homebrew tap (10.5.6) and the install script (10.5.7) take their `sha256` from `SHA256SUMS`, and the script
  can check a signature where cosign is present; macOS signing and notarization (10.5.25; 10.5.17 documented the
  install paths without them) are another signature, inside the binary, and change the archives' bytes before these
  checksums are made. The container images of
  11.5.3 can be signed by the same tool and identity, and an SBOM (15.4.2) is one more file in the list of item 1.
- Not chosen: a project key (a key and a secret to create and keep, which this decision avoids); GitHub artifact
  attestations alone (not a signature of each file's bytes; they can be added beside the bundles later); Sigstore's
  staging instance for dry runs (it would not prove the documented command).

## Amendment (2026-12-13, ROADMAP 10.5.23): who may make a release

A signature of this ADR says which workflow produced a release's files and nothing about who pushed its tag, and
nothing here keeps a published Release's files or its tag from being changed afterwards. Both are settings of the
repository, which only the maintainer can change. Read from the API on 2026-12-13: no ruleset, immutable releases
off, no tag and no release.

The maintainer's decisions (2026-12-13):

1. **Only the maintainer creates a release tag**: a tag ruleset on `refs/tags/v*` with the rule `creation` and the
   repository's admin role alone on its bypass list.
2. **Nobody moves or deletes one**: a second tag ruleset on the same pattern with `update`, `deletion` and
   `non_fast_forward` and an empty bypass list, which holds the maintainer too. Two rulesets, because a bypass list
   belongs to a ruleset and not to a rule. Redoing a tag before its Release is published means switching that
   ruleset off on purpose.
3. **GitHub's immutable releases are on** before the first tag: the files and the tag of a published Release
   cannot be changed, and a deleted Release's tag name cannot be used again, so a bad release is fixed with the
   next version. The `release` job already publishes the way GitHub recommends with this setting (item 9 above: a
   draft with every file, checked, then published), and neither `scripts/dist.sh` nor the workflow changes.
4. **The maintainer applies the settings**, with the commands of `docs/releasing.md` ("Who may make a release"),
   and tries them on a scratch tag before the first release tag. No command, script or workflow of the repository
   changes a setting.
5. **The repository reads them**: `cargo xtask release-settings` (`just release-settings`) prints both as GitHub's
   API answers, with `gh api` GETs only, and with `--check` fails unless they are decisions 1 to 3. It is a
   `cargo xtask` command and not a script like `scripts/dist.sh`: it runs on the maintainer's machine, where the
   toolchain is, and reads JSON, which xtask already does (`serde_json`). The checklist's step 7 runs it before a
   tag.
6. **ROADMAP 10.5.23 stays open (`[~]`) until the first tag**: its test is the page stating the settings as they
   are when the first release is made, and on 2026-12-13 they are not applied.

Consequences:

- "Nothing to configure in the repository's settings" (above) holds for signing. Who may release now is two
  settings, the tag rulesets and immutable releases, kept by hand: `--check` before each tag is what notices one
  that was changed or lost.
- The settings do not hold the maintainer's own account, which can switch a ruleset off or turn immutable releases
  off again; a Release published while they were on stays immutable.
- From GitHub's documentation as read on 2026-12-13, these are inferences, and the scratch tag or the first tag is
  their first proof: that the admin role's id is 5 and covers the owner of a personal account's repository; that
  the second ruleset lets the push that creates a tag through; that a draft made and published for an existing
  tag is not a creation or an update of the tag for the workflow's token; that a draft deleted after a failed run
  leaves the tag's name usable with immutable releases on; and that the setting is offered to a personal account
  on the free plan. `docs/releasing.md` lists them.
- Found on the way, not changed here because a change of `scripts/dist.sh` is a signing run: gh answers "release
  not found" also when its own question about drafts failed, which `publish` read as "no draft" (ROADMAP
  10.5.26; `publish` asks the list of releases too since then, item 9).

Not chosen: one ruleset with the four rules and the admin role on its bypass list (the maintainer could then move
or delete a release tag without switching anything off); a narrower pattern such as `v[0-9]*` (the decision is
every tag that starts with `v`); turning immutable releases on after the first release (that Release would stay
changeable); and a bash script for the read-back (its checks would need `jq` or untested `gh --jq` expressions).

## Amendment (2026-12-14, ROADMAP 10.5.23, 10.5.4): the first tag

**The settings** (ROADMAP 10.5.23). The maintainer applied decisions 1 to 3 of the amendment above at 04:26 UTC on
2026-12-14 with the commands of `docs/releasing.md` (rulesets 29450439 and 29450440, immutable releases on), and
`cargo xtask release-settings --check` printed "as decided" before the scratch tag, after it, and after the release.
The scratch tag `vprobe` was created (judged `bypass`) and refused a move and a deletion (`GH013`), and it was taken
away with the second ruleset switched off and on again; the tag `v0.1.0-alpha` was created the same way, at 04:43
UTC. Of the five inferences above, three held: the admin role (id 5) covers the owner of this personal account's
repository; the second ruleset let the creating pushes through; and the `release` job made and published the
Release of an existing tag. The fifth held for this repository: immutable releases could be turned on (its
account's plan was not read). The fourth, a deleted draft leaving the tag's name usable, was not exercised: no run
failed. GitHub also
answered the admin with `"bypass_actors": []`, so `--check` needed no change; its tests now hold GitHub's answers of
that day. Item 6 is met: ROADMAP 10.5.23 is ticked.

**The release run** (ROADMAP 10.5.4). The tag's run, 49214253219, passed its eleven jobs: `sign` signed the eleven
files, and `release` found no Release or draft, made the draft with the twenty-two files, downloaded and checked
them (each signature verifying for
`https://github.com/tomiok/persiaDB/.github/workflows/release.yml@refs/tags/v0.1.0-alpha`), and published the
Release at 04:50:18 UTC, marked as a pre-release and immutable. Its notes are byte for byte what
`scripts/dist.sh notes` prints from the section at the tag (100 599 bytes): the notice first, the cut inside
`### Added`, and the link to the changelog at the tag last. A download of the published files was checked twice:
by the maintainer with `sha256sum` (cosign was not installed there), and by Claude Code, an AI assistant, with the
pinned cosign 3.1.6 and the documented command, every signature verifying for the tag's identity and every archive
with one byte changed failing both its checksum and its signature. The maintainer set out that check on
2026-12-14: their own checksums and Claude Code's signature checks. Item 11 is met: ROADMAP 10.5.4 is ticked. No Mac
or Windows machine checked a download.

## Amendment (2026-12-19, ROADMAP 10.5.6): the Homebrew tap takes its `sha256` from the signed `SHA256SUMS`, with no secret

ROADMAP 10.5.6 asked for a tap whose formulae take their `sha256` "from the release's checksum file" and are
"updated by the release workflow". The release workflow's token reaches this repository alone. A job of it that
writes to another repository needs a stored credential (a personal access token, a deploy key or an app's key): the
first secret of this repository, against item 7 ("no secret is used") and the check that holds `release.yml` to it,
and a change of `release.yml`, whose pull request signs (item 6). Decided by the maintainer (2026-12-19):

1. **The tap is `tomiok/homebrew-persia`**, a public repository: `brew install tomiok/persia/persia`. It holds a
   formula for `persia` and one for `persia-server` (a placeholder until M11, which its description says), for macOS
   and Linux, on x86_64 and on 64-bit Arm: the address and the `sha256` of each target's archive in `on_macos` and
   `on_linux` blocks with `on_arm` and `on_intel` inside, `bin.install`, a test that requires `<binary> <version>`,
   and no `version` line (Homebrew reads it from the address, and its audit refuses a line that repeats it). The
   tap follows the newest Release, a pre-release included: it holds it once decision 3's workflow has run for it.
2. **`scripts/tap.sh` writes both formulae from a Release's `SHA256SUMS`**, after checking that file's signature
   with the documented command for item 4's identity, as `scripts/install.sh` does (`--no-signature` goes on
   without the check). A formula's `sha256` is so a line of a file the release workflow signed on the tag. Homebrew
   checks its download against that `sha256`, and checks no signature itself.
3. **The tap's own workflow runs the script**, started by hand with the tag (step 7 of the checklist in
   `docs/releasing.md`), and commits the formulae that changed with its own token, which reaches the tap alone. No
   secret is stored in either repository, item 7 stands as it is, and `release.yml` and `scripts/dist.sh` are byte
   for byte what they were: the change made no signing run. The leaf's "updated by the release workflow" is
   reworded to what was built. ROADMAP 10.5.17 is the precedent for a workflow started by hand and not a job of the
   release workflow: the job ADR-0076 had left undecided became `macos-install`, a workflow of its own (ADR-0076,
   the amendment "ROADMAP 10.5.17, the second" of 2026-12-13). The workflow takes the ref of this repository
   whose script it runs (default `main`), so a change of the script can be run from its pull request's branch
   before the merge. Such a run is no dry run: what that script writes is committed to the tap when it differs
   from what the tap holds. The one such run (10.5.6) wrote the formulae the tap held, and committed nothing.
4. **CI installs from the tap**: the `brew` job of `ci.yml`, on a Mac of each architecture and on Linux on x86_64 and
   on 64-bit Arm, requires `persia <version of the newest Release>` of the installed binary and audits both
   formulae (`brew audit --strict --online`; `brew style` on all but the Intel Mac). It fails between a release and
   the tap's update, which is what the hand-started step costs and how a forgotten one shows. It installs `persia`
   only: no CI run downloads `persia-server`'s archive.
5. **The tap ships before the macOS binaries are signed** (ROADMAP 10.5.25): `docs/releasing.md` says what a
   Homebrew install showed on the runners and what no runner shows.
6. **The release workflow starting the update itself** is ROADMAP 10.5.46 (v1.1): the credential it needs, and the
   one signing run of the pull request that changes `release.yml`, are decided there.

What this leaves:

- A user of the tap trusts the tap's repository: a formula is Ruby that Homebrew runs, and whoever can push to the
  tap decides what it installs. The tag rulesets and immutable releases of this repository (the amendment of
  2026-12-13) do not reach the tap, whose settings are the maintainer's.
- The script that runs in the tap's workflow is this repository's, at the ref the run names, and it is trusted with
  the tap: the job that runs it can write to the tap. The workflow's two checkouts take the token to fetch and do
  not keep it (`persist-credentials: false`), and of its two steps that run commands only the last, which commits,
  is given it. That keeps the token out of the script's environment and is no wall: the script runs before that
  step in the same job and checkout, where a git hook or a `PATH` entry it left would run with the token.
- Whoever can start the tap's workflow picks the `ref`, and so the script: a run with a ref other than `main`
  commits to the tap what an unmerged commit of this repository writes. Making such a run a dry run is a change of
  the tap's workflow, which is the maintainer's (the tap changes through its workflow or by the maintainer's hand).
- Not shown by any run: the workflow's commit and push, and a run with the default `ref`. The tap's first formulae
  were written with the script and pushed by hand, so its first run, which named the pull request's branch, found
  nothing to commit; the next release is the first run that commits (ROADMAP 10.5.47).

Not chosen: a job of `release.yml` with a credential for the tap, or a second workflow here that a release run
starts (both need the secret, and the first signs on every push of its pull request); formulae edited by hand from
a printed list of sums (no signature check, and a step that can be half done); `brew bump-formula-pr` and the
actions that wrap it, which replace one `url` and one `sha256` and do not reach the four pairs inside the `on_`
blocks (read in Homebrew's source, not run); a `version` line; and a cask, whose download Homebrew marks with the
quarantine attribute.

## Amendment (2026-12-19, ROADMAP 10.5.48 and 10.5.49): a run with another `ref` commits nothing on the tap's `main`, and CI downloads `persia-server`'s archive

Of the decisions that the review of the pull request of the amendment above (#200) left with the maintainer, four
are taken here: three about the tap (a run with another `ref`, the README's short-name lines, a license) and
whether CI downloads `persia-server`'s archive. The maintainer took the proposals made for them on the same day
(2026-12-19 in the maintainer's time zone, UTC-3; GitHub dates that merge and the runs named here that came after
it 2026-12-20, in UTC), after that pull request was merged:

1. **A run of the tap's workflow with a `ref` other than `main`, started on the tap's `main`, commits nothing**: it
   prints what the formulae would change and ends (the tap's commit `35039f8`). This replaces decision 3's sentence
   "Such a run is no dry run: what that script writes is committed to the tap when it differs from what the tap
   holds" and, in "What this leaves", the third item from "a run with a ref other than `main` commits" to its end:
   a change of the script can be run from its pull request's branch without reaching what the tap's users install.
   Started on another branch of the tap, the run commits there (read in the workflow, not run). The dry run is a
   test in the workflow's last step, made after the ref's script has run in the same job: it holds
   for a script that is trusted, and the script stays trusted as much as the tap's token is. Its lines were run
   against a local repository in both ways; no run on GitHub has reached it: the one run with another `ref`
   (50550373210, at the tap's `7001d8d`) was of the workflow before the change, and the workflow as changed has
   run once (run 50560411251, at the tap's `68f047c`), with the default `ref`, and found the formulae unchanged.
   That run also replaces the words "and a run with the default `ref`" in the fourth item of "What this leaves":
   the workflow's commit and push are still shown by no run.
2. **The tap's README gives the three commands of the short name** (`brew tap`, `brew trust`, `brew install persia`:
   the same commit), and the tap holds the license its formulae declare (Apache-2.0, the tap's commit `68f047c`).
   Both commits were pushed by hand, with the maintainer's word: the tap still changes through its workflow or by
   the maintainer's hand.
3. **CI's `brew` job downloads `persia-server`'s archive** with `brew fetch tomiok/persia/persia-server`, which
   fails when the formula's `sha256` is not the archive's (scratch run 50560492596, with every `sha256` of the
   formula changed). This replaces the second half of decision 4's last sentence ("no CI run downloads
   `persia-server`'s archive"): the job still installs `persia` only, and by Homebrew's source (read, not run with
   a changed sum) the audit asks only whether an address answers, so a wrong sum in that formula would have passed
   CI.

Unchanged: no secret in either repository, and `release.yml` and `scripts/dist.sh` byte for byte. Still open:
ROADMAP 10.5.46 (the release workflow starting the update) and 10.5.47 (the workflow's first commit).
