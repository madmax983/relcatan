//! Play Tuple Isles in a desktop window.

use std::process::ExitCode;

use anyhow::Result;
use gpui::{
    App, AppContext as _, Bounds, Focusable as _, TitlebarOptions, WindowBounds, WindowOptions,
    prelude::*, px, size,
};
use isles_cli::app::clock_seed;
use isles_gui::launch::{self, Opened, USAGE};
use isles_gui::table::Table;
use isles_gui::view::IslesView;
use relvar::StorageEngine;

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
        Err(e) => {
            eprintln!("tuple-isles-gui: {e:#}");
            ExitCode::FAILURE
        }
    }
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
        let bounds = Bounds::centered(None, size(px(1560.0), px(960.0)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            // Below this the panel and the board's labels get cramped.
            window_min_size: Some(size(px(1100.0), px(720.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("Tuple Isles".into()),
                ..TitlebarOptions::default()
            }),
            ..WindowOptions::default()
        };
        cx.open_window(options, |window, cx| {
            let view = cx.new(|cx| IslesView::new(table, cx));
            view.focus_handle(cx).focus(window, cx);
            view
        })
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        cx.activate(true);
    });
    ExitCode::SUCCESS
}
