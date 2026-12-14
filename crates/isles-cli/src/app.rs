//! The three ways to run the program: a new game, a loaded game, or bots
//! watched at play.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use isles::{Config, Game};
use relvar::{PersistentEngine, StorageEngine};

use crate::args::{Invocation, USAGE};
use crate::render::Style;
use crate::session::{Options, Outcome, Session};

/// Whether the invocation asked for plain output.
#[must_use]
pub const fn no_color_requested(inv: &Invocation) -> bool {
    match inv {
        Invocation::New(g) => g.no_color,
        Invocation::Load { no_color, .. } => *no_color,
        Invocation::Watch(w) => w.no_color,
        Invocation::Help => false,
    }
}

/// A seed from the clock, for games started without `--seed`.
#[must_use]
pub fn clock_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

/// Runs `inv`, reading commands from `input` and writing to `out`
/// (echoing each command line after its prompt when `echo` is set).
/// Returns how the game ended (`None` for `help`).
///
/// # Errors
///
/// A bad save directory, an output error or an engine fault.
pub fn run<R: BufRead, W: Write>(
    inv: &Invocation,
    input: R,
    mut out: W,
    color: bool,
    echo: bool,
) -> Result<Option<Outcome>> {
    let style = if color { Style::COLOR } else { Style::PLAIN };
    match inv {
        Invocation::Help => {
            writeln!(out, "{USAGE}")?;
            Ok(None)
        }
        Invocation::New(new) => {
            let config = new.config(clock_seed());
            let opts = Options {
                style,
                echo,
                ..Options::default()
            };
            if let Some(dir) = &new.save {
                let game = create_saved(dir, &config)?;
                let opts = Options {
                    saved_in: Some(dir.display().to_string()),
                    ..opts
                };
                play(game, input, out, opts).map(Some)
            } else {
                let game = Game::new_in_memory(&config)?;
                play(game, input, out, opts).map(Some)
            }
        }
        Invocation::Load { dir, .. } => {
            let game = load_saved(dir)?;
            let state = game.turn_state()?;
            writeln!(
                out,
                "Resumed the game saved in {} (turn {}, phase: {}).",
                dir.display(),
                state.turn,
                state.phase
            )?;
            let opts = Options {
                style,
                echo,
                saved_in: Some(dir.display().to_string()),
                ..Options::default()
            };
            play(game, input, out, opts).map(Some)
        }
        Invocation::Watch(w) => {
            let game = Game::new_in_memory(&w.config(clock_seed()))?;
            let opts = Options {
                style,
                bot_delay: Duration::from_millis(w.delay_ms),
                max_turns: Some(w.max_turns),
                saved_in: None,
                echo,
            };
            play(game, input, out, opts).map(Some)
        }
    }
}

fn play<E: StorageEngine, R: BufRead, W: Write>(
    game: Game<E>,
    input: R,
    out: W,
    opts: Options,
) -> Result<Outcome> {
    let mut session = Session::new(game, input, out, opts)?;
    session.intro()?;
    session.run()
}

/// The file every Relvar database directory holds (its catalog).
const CATALOG: &str = "catalog.db";

/// Starts a new game saved in `dir`, which must not exist yet.
///
/// The game is built in a fresh sibling directory and moved into place
/// with one `rename` once it is complete and closed, so a failed or
/// interrupted start never leaves a half-made game in `dir`.
///
/// # Errors
///
/// `dir` already exists (with a game, another database or anything else),
/// or Relvar cannot create or write the game.
pub fn create_saved(dir: &Path, config: &Config) -> Result<Game<PersistentEngine>> {
    if dir.exists() {
        if load_saved(dir).is_ok() {
            bail!(
                "{} already holds a game; resume it with: tuple-isles load {}",
                dir.display(),
                dir.display()
            );
        }
        bail!(
            "{} already exists but is not a saved Tuple Isles game; delete it or choose another directory",
            dir.display()
        );
    }
    let parent = match dir.parent() {
        Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let name = dir
        .file_name()
        .with_context(|| format!("{} is not a directory name", dir.display()))?;
    fs::create_dir_all(&parent).with_context(|| format!("cannot create {}", parent.display()))?;
    let staging = parent.join(format!(
        ".{}.new-{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        clock_seed()
    ));
    let built = build_in(&staging, config).and_then(|()| {
        fs::rename(&staging, dir).with_context(|| {
            format!(
                "cannot move the new game from {} to {}",
                staging.display(),
                dir.display()
            )
        })
    });
    if let Err(e) = built {
        // Best effort: the staging directory holds nothing worth keeping.
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    load_saved(dir)
}

/// Creates the game in `staging` and closes it.
fn build_in(staging: &Path, config: &Config) -> Result<()> {
    let engine = PersistentEngine::open(staging)
        .with_context(|| format!("cannot create a Relvar database in {}", staging.display()))?;
    let game = Game::create(engine, config)?;
    drop(game);
    Ok(())
}

/// Reopens the game saved in `dir`, refusing a directory that holds no
/// Relvar database (rather than creating one there).
///
/// # Errors
///
/// The directory does not exist, holds no Relvar database, or holds one
/// without a game.
pub fn load_saved(dir: &Path) -> Result<Game<PersistentEngine>> {
    if !dir.is_dir() || !dir.join(CATALOG).is_file() {
        bail!("no saved game in {}", dir.display());
    }
    let engine = PersistentEngine::open(dir)
        .with_context(|| format!("cannot open the Relvar database in {}", dir.display()))?;
    Game::resume(engine).with_context(|| format!("no saved game in {}", dir.display()))
}
