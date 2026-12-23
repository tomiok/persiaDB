//! The placeholder binary fails loudly until the server exists (ROADMAP 13.0), and answers only its version
//! (ROADMAP 10.5.3).

#![allow(missing_docs, clippy::unwrap_used)]

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_persia-server"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn says_not_implemented_and_exits_non_zero() {
    let out = run(&[]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"");
    assert_eq!(
        String::from_utf8(out.stderr).unwrap(),
        "persia-server: not implemented (ROADMAP 13.0)\n"
    );
}

#[test]
fn prints_its_version_and_exits_zero() {
    for flag in ["--version", "-V"] {
        let out = run(&[flag]);
        assert_eq!(out.status.code(), Some(0), "{flag}");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            format!("persia-server {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
        assert_eq!(out.stderr, b"", "{flag}");
    }
}

#[test]
fn every_other_invocation_still_fails() {
    for args in [
        &["--help"][..],
        &["-h"],
        &["serve"],
        &["version"],
        &["--Version"],
        &["--version", "extra"],
        &["extra", "--version"],
        &["--version", "--version"],
        &[""],
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        assert_eq!(out.stdout, b"", "{args:?}");
        assert_eq!(
            String::from_utf8(out.stderr).unwrap(),
            "persia-server: not implemented (ROADMAP 13.0)\n",
            "{args:?}"
        );
    }
}
