//! Never published (ROADMAP 10.1.55, ADR-0063): the home of the `persia-engine` integration tests that need
//! `persia-testutil`, the never-published synthetic corpus and query generators (`tests/relax_zero_results.rs`,
//! `tests/relax_quality.rs`). The engine's own package ships its tests with everything they read, so a test of the
//! published engine builds from the package alone. This library is empty; `cargo test -p persia-engine-tests` runs
//! the suites, and `cargo test --workspace` includes them as before.
#![forbid(unsafe_code)]
