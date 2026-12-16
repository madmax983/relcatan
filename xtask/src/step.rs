//! A task is a list of [`Step`]s: plain data that tests compare with the
//! commands CI runs, and that `--dry-run` prints instead of running.

use std::fmt;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// One command of a task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
}

impl Step {
    /// A `cargo` command. It runs the `cargo` that started the xtask (the
    /// `CARGO` variable cargo sets), so every task uses the same toolchain.
    pub fn cargo(args: &[&str]) -> Self {
        Self::new("cargo", args)
    }

    /// Any other program, found on `PATH`.
    pub fn new(program: impl Into<String>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(ToString::to_string).collect(),
            env: Vec::new(),
        }
    }

    /// Sets an environment variable for this command only.
    #[must_use]
    pub fn env(mut self, key: &str, value: impl Into<String>) -> Self {
        self.env.push((key.to_owned(), value.into()));
        self
    }

    /// The program to start: `cargo` is the one running this xtask.
    fn program_path(&self) -> String {
        if self.program == "cargo" {
            std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_owned())
        } else {
            self.program.clone()
        }
    }

    /// Runs the command in `root`, echoing it first.
    ///
    /// # Errors
    ///
    /// Returns an error naming the command if it cannot start or exits
    /// non-zero.
    pub fn run(&self, root: &Path) -> Result<()> {
        eprintln!("$ {self}");
        let status = Command::new(self.program_path())
            .args(&self.args)
            .envs(self.env.iter().map(|(k, v)| (k, v)))
            .current_dir(root)
            .status()
            .with_context(|| format!("could not start `{self}`"))?;
        if !status.success() {
            bail!("`{self}` failed ({status})");
        }
        Ok(())
    }

    /// Whether the command runs and exits zero, with its output discarded.
    /// Used to probe for optional tools.
    pub fn succeeds_quietly(&self, root: &Path) -> bool {
        Command::new(self.program_path())
            .args(&self.args)
            .current_dir(root)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

impl fmt::Display for Step {
    /// Renders the step as a shell line, e.g. `A=1 cargo test --release`;
    /// an argument holding a space is single-quoted.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (key, value) in &self.env {
            write!(f, "{key}={value} ")?;
        }
        f.write_str(&self.program)?;
        for arg in &self.args {
            if arg.contains(' ') {
                write!(f, " '{arg}'")?;
            } else {
                write!(f, " {arg}")?;
            }
        }
        Ok(())
    }
}

/// Runs each step in order, stopping at the first failure. With `dry_run`,
/// prints the steps instead.
///
/// # Errors
///
/// Returns the first failing step's error.
pub fn run_all(steps: &[Step], root: &Path, dry_run: bool) -> Result<()> {
    for step in steps {
        if dry_run {
            println!("{step}");
        } else {
            step.run(root)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn here() -> std::path::PathBuf {
        std::env::current_dir().expect("cwd")
    }

    #[test]
    fn display_renders_env_program_and_args() {
        let step = Step::cargo(&["test", "--release"]).env("A", "1");
        assert_eq!(step.to_string(), "A=1 cargo test --release");
    }

    #[test]
    fn display_quotes_arguments_with_spaces() {
        let step = Step::new("codesign", &["-s", "-", "dist/Tuple Isles.app"]);
        assert_eq!(step.to_string(), "codesign -s - 'dist/Tuple Isles.app'");
    }

    #[test]
    fn run_succeeds_on_a_passing_command() {
        Step::cargo(&["--version"])
            .run(&here())
            .expect("cargo --version");
    }

    #[test]
    fn run_reports_a_failing_command() {
        let err = Step::cargo(&["no-such-subcommand-xtask"])
            .run(&here())
            .expect_err("an unknown subcommand fails");
        assert!(
            err.to_string().contains("no-such-subcommand-xtask"),
            "{err}"
        );
    }

    #[test]
    fn run_reports_a_missing_program() {
        let err = Step::new("no-such-program-xtask", &[])
            .run(&here())
            .expect_err("a missing program fails");
        assert!(err.to_string().contains("could not start"), "{err}");
    }

    #[test]
    fn quiet_probe_tells_present_from_missing_tools() {
        assert!(Step::new("cargo", &["--version"]).succeeds_quietly(&here()));
        assert!(!Step::new("no-such-program-xtask", &[]).succeeds_quietly(&here()));
    }

    #[test]
    fn dry_run_runs_nothing() {
        run_all(&[Step::cargo(&["no-such-subcommand-xtask"])], &here(), true)
            .expect("a dry run executes nothing");
    }

    #[test]
    fn run_all_stops_at_the_first_failure() {
        let steps = [
            Step::cargo(&["no-such-subcommand-xtask"]),
            Step::new("no-such-program-xtask", &[]),
        ];
        let err = run_all(&steps, &here(), false).expect_err("the first step fails");
        assert!(
            err.to_string().contains("no-such-subcommand-xtask"),
            "{err}"
        );
    }
}
