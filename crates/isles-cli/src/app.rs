//! The three ways to run the program: a new game, a loaded game, or bots
//! watched at play.

use std::io::{BufRead, Write};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use isles::schema::names as n;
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

/// Starts a new game saved in `dir`, refusing a directory that already
/// holds a game (or any other Relvar database).
///
/// # Errors
///
/// The directory holds a database, or Relvar cannot open or write it.
pub fn create_saved(dir: &Path, config: &Config) -> Result<Game<PersistentEngine>> {
    {
        let db = relvar::open(dir)
            .with_context(|| format!("cannot open a Relvar database in {}", dir.display()))?;
        if db.relvar_exists(n::GAME) {
            bail!(
                "{} already holds a game; resume it with: tuple-isles load {}",
                dir.display(),
                dir.display()
            );
        }
        if !db.list_relvars().is_empty() {
            bail!(
                "{} holds a Relvar database that is not a Tuple Isles game",
                dir.display()
            );
        }
    }
    let engine = PersistentEngine::open(dir)
        .with_context(|| format!("cannot open a Relvar database in {}", dir.display()))?;
    Ok(Game::create(engine, config)?)
}

/// Reopens the game saved in `dir`.
///
/// # Errors
///
/// The directory does not exist or holds no game.
pub fn load_saved(dir: &Path) -> Result<Game<PersistentEngine>> {
    if !dir.is_dir() {
        bail!("there is no saved game at {}", dir.display());
    }
    let engine = PersistentEngine::open(dir)
        .with_context(|| format!("cannot open the Relvar database in {}", dir.display()))?;
    Game::resume(engine).with_context(|| format!("no game is saved in {}", dir.display()))
}
