# Releasing Persia DB

The checklist a release follows, in order. What a version number promises is [`docs/stability.md`](./stability.md).
Nothing is released yet: the first release is `v0.1.0-alpha` (ROADMAP 10.5.2).

## Checklist

1. **Supported versions.** Update the table in [`SECURITY.md`](../SECURITY.md) and the same table in
   [`docs/stability.md`](./stability.md#supported-versions), following the policy above it: add the new release
   line (`MAJOR.MINOR.x`) when the release starts one, and remove or date the lines whose support ends with it.
   `cargo test -p xtask` fails when the line of the workspace's version is missing from the table in `SECURITY.md`, or
   when the two tables differ.
