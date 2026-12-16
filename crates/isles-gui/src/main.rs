//! Play Tuple Isles in a desktop window.

// A release build is a Windows GUI program, so starting it from Explorer
// opens no console window beside the game. Started from a terminal it then
// prints nothing; `cargo run` and CI's smoke step (run from bash) still
// pass it their output handles. Debug builds keep the console for logs.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::cell::Cell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use gpui::{
    App, AppContext as _, AsyncApp, Bounds, Focusable as _, Task, TaskExt as _, TitlebarOptions,
    WindowBounds, WindowHandle, WindowOptions, px, size,
};
use isles_cli::app::clock_seed;
use isles_gui::launch::{self, Opened, Smoke, USAGE};
use isles_gui::table::Table;
use isles_gui::view::IslesView;
use relvar::{InMemoryEngine, StorageEngine};

/// How often a smoke check looks at the window.
const SMOKE_POLL: Duration = Duration::from_millis(50);

/// The exit code of a smoke check that gpui never let finish (no event
/// loop, a window that never opened): the watchdog thread ends the process.
const SMOKE_HUNG: i32 = 3;

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let launch = match launch::parse(&argv, clock_seed()) {
        Ok(launch) => launch,
        Err(e) => {
            eprintln!("tuple-isles-gui: {e}");
            return ExitCode::from(2);
        }
    };
    match launch::open(launch) {
        Ok(None) => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Ok(Some(Opened::Memory(game, opts))) => run(Table::new(game, opts)),
        Ok(Some(Opened::Saved(game, opts))) => run(Table::new(game, opts)),
        Ok(Some(Opened::Smoke(game, opts, smoke))) => run_smoke(Table::new(game, opts), smoke),
        Err(e) => {
            eprintln!("tuple-isles-gui: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// The game window's size, title and minimum size.
fn window_options(cx: &App) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(1560.0), px(960.0)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        // Below this the panel and the board's labels get cramped.
        window_min_size: Some(size(px(1100.0), px(720.0))),
        titlebar: Some(TitlebarOptions {
            title: Some("Tuple Isles".into()),
            ..TitlebarOptions::default()
        }),
        ..WindowOptions::default()
    }
}

/// Opens the game window on `table`, focused (gpui opens windows
/// asynchronously).
fn open_window<E: StorageEngine + 'static>(
    table: Table<E>,
    cx: &mut App,
) -> Task<Result<WindowHandle<IslesView<E>>>> {
    cx.open_window(window_options(cx), |window, cx| {
        let view = cx.new(|cx| IslesView::new(table, cx));
        view.focus_handle(cx).focus(window, cx);
        view
    })
}

/// Opens the window and runs until it is closed.
fn run<E: StorageEngine + 'static>(table: Result<Table<E>>) -> ExitCode {
    let table = match table {
        Ok(table) => table,
        Err(e) => {
            eprintln!("tuple-isles-gui: {e:#}");
            return ExitCode::FAILURE;
        }
    };
    gpui_platform::application().run(move |cx: &mut App| {
        if let Err(e) = require_display(cx.compositor_name()) {
            eprintln!("tuple-isles-gui: {e:#}");
            std::process::exit(1);
        }
        isles_gui::menu::install(cx);
        open_window(table, cx).detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}

/// `--smoke`: opens the real window on a bots-only game, waits until it
/// has been drawn and the bots' moves have added `smoke.log_lines` lines to
/// the log, then quits. Exits 0 only if all of that happened in time.
///
/// Every failure ends the process at once with a non-zero code rather than
/// asking gpui to quit: on macOS quitting the application exits the process
/// with 0 from inside the event loop, so a failure must not go that way.
fn run_smoke(table: Result<Table<InMemoryEngine>>, smoke: Smoke) -> ExitCode {
    let table = match table {
        Ok(table) => table,
        Err(e) => smoke_failed(&e),
    };
    // Whatever gpui does (an event loop that never starts, a window that
    // never appears), the check ends.
    let limit = smoke.timeout + Duration::from_secs(10);
    std::thread::spawn(move || {
        std::thread::sleep(limit);
        eprintln!("tuple-isles-gui --smoke: failed: no result after {limit:?}");
        std::process::exit(SMOKE_HUNG);
    });
    let passed = Rc::new(Cell::new(false));
    let passed_in_app = passed.clone();
    let passed_at_close = passed.clone();
    gpui_platform::application().run(move |cx: &mut App| {
        if let Err(e) = require_display(cx.compositor_name()) {
            smoke_failed(&e);
        }
        isles_gui::menu::install(cx);
        let opening = open_window(table, cx);
        cx.spawn(async move |cx: &mut AsyncApp| {
            let window = match opening.await {
                Ok(window) => window,
                Err(e) => smoke_failed(&e.context("could not open the window")),
            };
            match watch_smoke(window, smoke, cx).await {
                Ok(report) => {
                    println!("tuple-isles-gui --smoke: ok: {report}");
                    passed_in_app.set(true);
                    cx.update(|cx| cx.quit());
                }
                Err(e) => smoke_failed(&e),
            }
        })
        .detach();
        cx.on_window_closed(move |cx, _| {
            if passed_at_close.get() {
                cx.quit();
            } else {
                smoke_failed(&anyhow!("the window closed before the check finished"));
            }
        })
        .detach();
        cx.activate(true);
    });
    if passed.get() {
        ExitCode::SUCCESS
    } else {
        eprintln!("tuple-isles-gui --smoke: failed: the window closed before the check finished");
        ExitCode::FAILURE
    }
}

/// Fails when gpui found no display to open a window on. On Linux, with
/// neither `DISPLAY` nor `WAYLAND_DISPLAY` set, gpui runs headless: windows
/// lay out but nothing is drawn, so the game would run unseen (and a smoke
/// check would pass without proving anything).
fn require_display(compositor: &str) -> Result<()> {
    if compositor == "headless" {
        bail!(
            "no display to open a window on (neither DISPLAY nor WAYLAND_DISPLAY is set); \
             play in the terminal with tuple-isles, or run under xvfb-run"
        );
    }
    Ok(())
}

/// Reports a failed smoke check and ends the process with code 1.
fn smoke_failed(e: &anyhow::Error) -> ! {
    eprintln!("tuple-isles-gui --smoke: failed: {e:#}");
    std::process::exit(1);
}

/// Polls the window until the board has been painted and the bots' moves
/// have added `smoke.log_lines` lines to the log, returning what it saw.
// gpui runs it on its foreground executor, on the main thread, which never
// moves a future between threads: it need not be `Send` (and cannot be,
// holding the app's context).
#[allow(clippy::future_not_send)]
async fn watch_smoke(
    window: WindowHandle<IslesView<InMemoryEngine>>,
    smoke: Smoke,
    cx: &AsyncApp,
) -> Result<String> {
    let started = Instant::now();
    let first_log = window.read_with(cx, |view, _| view.table().log().len())?;
    loop {
        cx.background_executor().timer(SMOKE_POLL).await;
        let (painted, logged, failure, turn) = window.read_with(cx, |view, _| {
            (
                view.board_bounds().is_some(),
                view.table().log().len(),
                view.failure().map(str::to_owned),
                view.snapshot().map_or(0, |s| s.turn),
            )
        })?;
        if let Some(failure) = failure {
            bail!("the game stopped: {failure}");
        }
        let lines = logged.saturating_sub(first_log);
        if painted && lines >= smoke.log_lines {
            return Ok(format!(
                "opened the window, drew the island and the bots played on \
                 ({lines} new log lines, turn {turn}) in {:.1}s",
                started.elapsed().as_secs_f32()
            ));
        }
        if started.elapsed() > smoke.timeout {
            bail!(
                "after {:?}: board painted: {painted}, new log lines: {lines} of {}",
                smoke.timeout,
                smoke.log_lines
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression: with no display, gpui on Linux ran headless, so the game
    /// opened an invisible window and `--smoke` passed without drawing.
    #[test]
    fn regression_headless_gpui_is_refused_not_run_unseen() {
        let err = require_display("headless").unwrap_err().to_string();
        assert!(err.contains("no display"), "{err}");
        assert!(err.contains("tuple-isles"), "{err}");
    }

    #[test]
    fn a_real_compositor_or_none_reported_is_a_display() {
        // X11 and Wayland report their compositor; macOS and Windows report "".
        for name in ["", "X11", "Wayland"] {
            require_display(name).unwrap();
        }
    }
}
