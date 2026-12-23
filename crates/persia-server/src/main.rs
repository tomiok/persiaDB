//! Persia DB gRPC + HTTP server (SPEC §12).
//!
//! **Placeholder until ROADMAP 13.0** (the server the query nodes run; the rest of M11 comes after v1.0). No server
//! is implemented: the binary says so and exits with status 1, so a script or a container that starts it fails
//! instead of appearing to run. The one thing it answers is its version
//! (`persia-server --version` or `-V`, alone): the release workflow runs each binary it packages and compares that line
//! with the release's version (ROADMAP 10.5.3).
#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let asks_version = matches!(
        (args.next(), args.next()),
        (Some(flag), None) if flag == "--version" || flag == "-V"
    );
    if asks_version {
        // The line clap prints for `persia --version`: the binary's name, a space, the version.
        println!("persia-server {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    eprintln!("persia-server: not implemented (ROADMAP 13.0)");
    ExitCode::FAILURE
}
