//! How a failure becomes a gRPC status.
//!
//! Provisional (ROADMAP 13.0.4): every embedded error answers `UNKNOWN` with its message. The table of SPEC §12.2,
//! the `persia-error-code` key and the message policy are ROADMAP 13.0.8, which replaces this module's bodies.

use tonic::Status;

/// The status of a failed embedded call.
pub(crate) fn from_error(err: &persia::Error) -> Status {
    Status::unknown(err.to_string())
}

/// The status of a call that reached a node whose database is not open: it is `starting` or `stopping`.
pub(crate) fn not_serving(doing: &str) -> Status {
    Status::unavailable(format!("the server is {doing}"))
}

/// The status of a call of `persia.proto` that the server does not serve yet; `leaf` is the ROADMAP leaf that
/// wires it.
pub(crate) fn unserved(call: &str, leaf: &str) -> Status {
    Status::unimplemented(format!("{call} is not served yet (ROADMAP {leaf})"))
}
