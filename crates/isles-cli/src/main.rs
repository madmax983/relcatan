//! Play Tuple Isles in the terminal.

use std::io::{self, IsTerminal as _};
use std::process::ExitCode;

use isles_cli::{app, args};

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let invocation = match args::parse(&argv) {
        Ok(inv) => inv,
        Err(e) => {
            eprintln!("tuple-isles: {e}");
            return ExitCode::from(2);
        }
    };
    let color = !app::no_color_requested(&invocation)
        && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
        && io::stdout().is_terminal();
    let echo = !io::stdin().is_terminal();
    let stdin = io::stdin().lock();
    let stdout = io::stdout().lock();
    match app::run(&invocation, stdin, stdout, color, echo) {
        Ok(_) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tuple-isles: {e:#}");
            ExitCode::FAILURE
        }
    }
}
