# Security policy

Persia DB parses bytes from disk, network and users, and stores data people care about.
We treat memory-safety bugs, panics on hostile input, data loss and data corruption as security issues.

## Supported versions

The first release is `v0.1.0-alpha`, a pre-release with an unstable on-disk format: its line, `0.1.x`, and `main`
receive fixes. What each version promises is [`docs/stability.md`](./docs/stability.md).

A **release line** is `MAJOR.MINOR.x`: every patch release of one minor release. Fixes land on `main` first and are
released as patches of the lines below.

- **Before 1.0**, only the newest `0.x` line receives fixes, bug fixes and security fixes alike. A new `0.x` minor
  release ends the support of the line before it on the day it ships: upgrade to the new line.
- **From 1.0**, the newest minor line of the newest major receives bug fixes and security fixes. The minor line
  before it receives security fixes for **3 months** after its successor ships. When a new major ships, the last minor
  line of the previous major receives security fixes for **6 months**.

The table names each line that receives fixes today. The release checklist
([`docs/releasing.md`](./docs/releasing.md)) updates it at every release, and a repository check fails when the line of
the workspace's version is missing from it.

| Release line | Bug fixes | Security fixes | Until |
|---|---|---|---|
| `main` | ✅ | ✅ | always: every fix lands here first |
| `0.1.x` | ✅ | ✅ | the day the next `0.x` minor release (`0.2.0`) ships |

## Reporting a vulnerability

**Please do not open a public issue.** Instead, use one of:

- GitHub private reporting: <https://github.com/tomiok/persiaDB/security/advisories/new>
- Email: <tomaslingotti@gmail.com>, with subject starting `[persia-security]`

Include the affected version or commit, a minimal reproduction (an input file or a sequence of operations),
and the impact you observed (panic, wrong results, data loss, corruption, resource exhaustion).

We aim to acknowledge within 3 working days and to agree on a fix and disclosure timeline with you.
Reporters are credited in the advisory unless they ask not to be.

## Verifying a release download

A release's archives come with a `SHA256SUMS` file and a keyless Sigstore signature of it and of each archive, made
by the release workflow of this repository on the release's tag. The commands that check a download, and what a
signature does and does not say, are in
[`docs/releasing.md`](./docs/releasing.md#verifying-a-download). The first release with them is `v0.1.0-alpha`.

## In scope

- Panics, undefined behavior, or unbounded memory/CPU use when opening or reading a crafted database,
  segment, WAL, blob pack, or network request (SPEC §17).
- Writes acknowledged under `Fsync` durability (the default, SPEC §8.2) lost, or committed data
  corrupted, after a crash (SPEC §4.5, §8.6). Loss of un-synced writes under `Buffered`/`Async` is by design.
- Path traversal through collection or blob names (SPEC §17).
- Authentication or authorization bypass in `persia-server`.
- Secrets leaking into logs or debug output.

## Out of scope

- Attacks that need write access to the database files themselves, other than crafted-input parsing bugs.
- Denial of service through query volume alone (use rate limiting in front of the server).
- Encryption at rest: not provided by the format in v1 (SPEC §1.2); use storage-level encryption.
