//! The real `tuple-isles` binary, driven through a pipe.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::process::{Command, Stdio};

fn run(args: &[&str], input: &str, env: &[(&str, &str)]) -> (bool, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_tuple-isles"));
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn help_prints_usage() {
    let (ok, out, _) = run(&["--help"], "", &[]);
    assert!(ok);
    assert!(out.contains("USAGE:"));
    assert!(out.contains("tuple-isles load DIR"));
}

#[test]
fn bad_arguments_exit_with_an_error() {
    let (ok, _, err) = run(&["--seed", "soon"], "", &[]);
    assert!(!ok);
    assert!(err.contains("--seed expects a number"), "{err}");
}

#[test]
fn piped_output_is_plain_and_echoes_commands() {
    let (ok, out, err) = run(&["--seed", "3"], "board\nquit\n", &[]);
    assert!(ok, "{err}");
    assert!(!out.contains('\x1b'), "not a terminal: no colours");
    assert!(
        !out.contains("seed"),
        "a human plays: the seed stays hidden"
    );
    assert!(out.contains("]> board\n"), "the command is echoed");
    for id in 0..19 {
        assert!(out.contains(&format!("#{id} ")), "hex {id}");
    }
    assert!(out.contains("Goodbye"));
}

#[test]
fn no_color_env_is_respected() {
    let (ok, out, _) = run(&["--seed", "3"], "q\n", &[("NO_COLOR", "1")]);
    assert!(ok);
    assert!(!out.contains('\x1b'));
}
