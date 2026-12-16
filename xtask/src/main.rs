//! `cargo xtask <task>`: the Tuple Isles CI, runnable locally.
//!
//! - `cargo xtask ci`: format check, clippy (warnings denied), the
//!   release test suite and rustdoc (warnings denied), the same commands as
//!   the CI jobs.
//! - `cargo xtask verus`: rejects trusted escape hatches in `verify/verus/`,
//!   then checks the kernel proofs with the pinned Verus release
//!   (downloaded into `target/verus/<version>` on first use; set `VERUS` to
//!   a local `verus` binary to skip the download).
//! - `cargo xtask coverage`: line coverage with `cargo llvm-cov`, failing
//!   below 85%.
//! - `cargo xtask package [--universal]`: release builds of the window and
//!   the terminal game, packaged for this system (a signed `.app` in a
//!   `.zip` on macOS, a `.zip` on Windows, a `.tar.gz` on Linux) in
//!   `<target>/package/`; see [`package`].
//!
//! `--dry-run` prints the commands instead of running them.

mod package;
mod step;
mod verus;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};

use crate::step::{Step, run_all};

/// The minimum line coverage `cargo xtask coverage` accepts, in percent.
const COVERAGE_MIN: &str = "85";

const USAGE: &str = "\
usage: cargo xtask <task> [--dry-run] [--universal]

tasks:
  ci        cargo fmt --check, clippy -D warnings, cargo test --release,
            cargo doc (warnings denied)
  verus     check the kernel proofs in verify/verus with the pinned Verus
            (VERUS=<path> uses a local binary instead of downloading one)
  coverage  line coverage with cargo llvm-cov, failing below 85%
  package   release builds of tuple-isles-gui and tuple-isles, packaged for
            this system in <target>/package/: on macOS \"Tuple Isles.app\"
            (ad-hoc signed) in a .zip, on Windows a .zip, on Linux a .tar.gz

options:
  --dry-run   print the commands instead of running them
  --universal with package on macOS: build for Apple Silicon and Intel and
              join them into one app";

/// A task to run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Task {
    /// fmt, clippy and tests.
    Ci,
    /// The Verus proofs.
    Verus,
    /// Line coverage.
    Coverage,
    /// Release archives for this system.
    Package,
    /// Print the usage.
    Help,
}

/// What the command line asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cli {
    task: Task,
    dry_run: bool,
    /// `package` on macOS: both Mac architectures in one app.
    universal: bool,
}

/// Parses the arguments after `cargo xtask`.
fn parse(args: &[String]) -> Result<Cli> {
    let mut task = None;
    let mut dry_run = false;
    let mut universal = false;
    for arg in args {
        let next = match arg.as_str() {
            "--dry-run" => {
                dry_run = true;
                continue;
            }
            "--universal" => {
                universal = true;
                continue;
            }
            "ci" => Task::Ci,
            "verus" => Task::Verus,
            "coverage" => Task::Coverage,
            "package" => Task::Package,
            "help" | "-h" | "--help" => Task::Help,
            other => bail!("unknown argument `{other}`\n\n{USAGE}"),
        };
        if task.replace(next).is_some() {
            bail!("give one task at a time\n\n{USAGE}");
        }
    }
    let task = task.unwrap_or(Task::Help);
    if universal && task != Task::Package {
        bail!("--universal goes with the package task\n\n{USAGE}");
    }
    Ok(Cli {
        task,
        dry_run,
        universal,
    })
}

/// The checks every commit must pass, as CI runs them.
fn ci_steps() -> Vec<Step> {
    vec![
        Step::cargo(&["fmt", "--all", "--", "--check"]),
        Step::cargo(&[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ]),
        Step::cargo(&["test", "--workspace", "--release"]),
        Step::cargo(&["doc", "--workspace", "--no-deps"]).env("RUSTDOCFLAGS", "-D warnings"),
    ]
}

/// Line coverage of the game crates (the xtask itself only drives tools).
fn coverage_steps() -> Vec<Step> {
    vec![Step::cargo(&[
        "llvm-cov",
        "--workspace",
        "--exclude",
        "xtask",
        "--fail-under-lines",
        COVERAGE_MIN,
    ])]
}

/// The workspace root: the parent of this crate.
fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Cargo's target directory: `CARGO_TARGET_DIR` (relative to the root) or
/// `<root>/target`.
fn target_dir(root: &Path, configured: Option<&str>) -> PathBuf {
    configured
        .filter(|d| !d.is_empty())
        .map_or_else(|| root.join("target"), |d| root.join(d))
}

/// Runs `cli`'s task in `root`.
fn run(cli: Cli, root: &Path) -> Result<()> {
    match cli.task {
        Task::Help => {
            println!("{USAGE}");
            Ok(())
        }
        Task::Ci => run_all(&ci_steps(), root, cli.dry_run),
        Task::Verus => {
            let configured = std::env::var("CARGO_TARGET_DIR").ok();
            let target = target_dir(root, configured.as_deref());
            verus::run(root, &target, cli.dry_run)
        }
        Task::Package => {
            let configured = std::env::var("CARGO_TARGET_DIR").ok();
            let cargo_toml = std::fs::read_to_string(root.join("Cargo.toml"))
                .context("could not read the workspace's Cargo.toml")?;
            let package = package::Package {
                os: package::System::host(),
                arch: std::env::consts::ARCH.to_owned(),
                universal: cli.universal,
                version: package::workspace_version(&cargo_toml)?,
                root: root.to_path_buf(),
                target: target_dir(root, configured.as_deref()),
            };
            package::run(&package, cli.dry_run)
        }
        Task::Coverage => {
            if !cli.dry_run && !Step::cargo(&["llvm-cov", "--version"]).succeeds_quietly(root) {
                bail!(
                    "cargo-llvm-cov is not installed; install it with\n  \
                     rustup component add llvm-tools-preview\n  \
                     cargo install cargo-llvm-cov --locked"
                );
            }
            run_all(&coverage_steps(), root, cli.dry_run)
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match parse(&args).and_then(|cli| run(cli, &workspace_root())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn lines(steps: &[Step]) -> Vec<String> {
        steps.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn parses_each_task_and_the_dry_run_flag() {
        assert_eq!(
            parse(&args(&["ci"])).expect("ci"),
            Cli {
                task: Task::Ci,
                dry_run: false,
                universal: false,
            }
        );
        assert_eq!(
            parse(&args(&["--dry-run", "verus"])).expect("verus"),
            Cli {
                task: Task::Verus,
                dry_run: true,
                universal: false,
            }
        );
        assert_eq!(
            parse(&args(&["coverage", "--dry-run"]))
                .expect("coverage")
                .task,
            Task::Coverage
        );
        assert_eq!(parse(&args(&["--help"])).expect("help").task, Task::Help);
        assert_eq!(
            parse(&args(&["package", "--universal"])).expect("package"),
            Cli {
                task: Task::Package,
                dry_run: false,
                universal: true,
            }
        );
    }

    #[test]
    fn universal_goes_only_with_package() {
        assert!(parse(&args(&["ci", "--universal"])).is_err());
        assert!(parse(&args(&["--universal"])).is_err());
    }

    #[test]
    fn no_task_prints_help() {
        assert_eq!(parse(&[]).expect("empty").task, Task::Help);
    }

    #[test]
    fn rejects_unknown_arguments_and_two_tasks() {
        assert!(parse(&args(&["deploy"])).is_err());
        assert!(parse(&args(&["ci", "verus"])).is_err());
    }

    #[test]
    fn ci_runs_fmt_clippy_release_tests_and_docs() {
        assert_eq!(
            lines(&ci_steps()),
            [
                "cargo fmt --all -- --check",
                "cargo clippy --workspace --all-targets -- -D warnings",
                "cargo test --workspace --release",
                "RUSTDOCFLAGS=-D warnings cargo doc --workspace --no-deps",
            ]
        );
    }

    #[test]
    fn coverage_fails_under_85_percent() {
        assert_eq!(
            lines(&coverage_steps()),
            ["cargo llvm-cov --workspace --exclude xtask --fail-under-lines 85"]
        );
    }

    #[test]
    fn target_dir_honours_cargo_target_dir() {
        let root = Path::new("/w");
        assert_eq!(target_dir(root, None), Path::new("/w/target"));
        assert_eq!(target_dir(root, Some("")), Path::new("/w/target"));
        assert_eq!(target_dir(root, Some("out")), Path::new("/w/out"));
        assert_eq!(target_dir(root, Some("/t")), Path::new("/t"));
    }

    #[test]
    fn the_workspace_root_holds_the_proofs() {
        assert!(workspace_root().join(verus::PROOF_ROOT).is_file());
    }

    #[test]
    fn dry_runs_succeed_without_running_anything() {
        let root = workspace_root();
        for task in [Task::Ci, Task::Coverage, Task::Package, Task::Help] {
            run(
                Cli {
                    task,
                    dry_run: true,
                    universal: false,
                },
                &root,
            )
            .expect("dry run");
        }
    }
}
