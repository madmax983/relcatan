//! The command line, shared with the terminal game, and opening the game it
//! asks for.
//!
//! `tuple-isles-gui` takes the same arguments as `tuple-isles` (parsed by
//! [`isles_cli::args`]) and creates and loads saved games with the same
//! rules ([`isles_cli::app::create_saved`] builds a new game beside its
//! directory and moves it into place in one rename, so a failed start never
//! leaves half a game behind).

use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use isles::{Config, Game};
use isles_cli::app;
use isles_cli::args::{self, Invocation};
use relvar::{InMemoryEngine, PersistentEngine};

use crate::table::Options;

/// The usage text printed by `--help`.
pub const USAGE: &str = "\
Tuple Isles in a window: a hex-island trading and building game whose whole state lives in Relvar.

USAGE:
    tuple-isles-gui [new] [--seed N] [--players LIST] [--save DIR] [--delay MS]
    tuple-isles-gui load DIR [--delay MS]
    tuple-isles-gui watch [--seed N] [--players N] [--delay MS] [--max-turns N]
    tuple-isles-gui --smoke [--seed N] [--players N] [--delay MS]
    tuple-isles-gui help | --help

COMMANDS:
    new      Start a new game (the default). One human \"You\" against three bots
             unless --players says otherwise.
    load     Resume a game saved with --save (by this program or by tuple-isles).
    watch    Bots only: watch a whole game play out.
    --smoke  A start-up check (used by CI on every platform): open the window on
             a bots-only game, draw it, let the bots play a few moves, quit.
             Exits 0 if all of that worked, non-zero otherwise.

OPTIONS:
    --seed N          Seed the island, the charter deck and every roll (default: the clock).
    --players LIST    Seats in turn order, e.g. \"Ada:human,Rook:bot,Wren:bot\" (2 to 4);
                      several humans share the window (hotseat).
                      With watch, the number of bots instead (default 4).
    --save DIR        Keep the game in a Relvar database in DIR; every move is durable.
    --delay MS        The pause before each bot move (default 600; with watch, 400).
    --max-turns N     With watch, stop after this many turns (default 400).";

/// The pause before each bot move when one human or more plays.
pub const BOT_DELAY: Duration = Duration::from_millis(600);

/// The pause before each bot move in a bots-only game, unless `--delay` says otherwise.
pub const WATCH_DELAY: Duration = Duration::from_millis(400);

/// The island a smoke check plays on unless `--seed` names another: every
/// run checks the same game.
pub const SMOKE_SEED: u64 = 7;

/// How many lines the bots' moves must add to the log before a smoke check
/// passes (the first moves are the setup placements, so the board changes
/// under them).
pub const SMOKE_LOG_LINES: usize = 12;

/// The pause before each bot move in a smoke check.
pub const SMOKE_DELAY: Duration = Duration::from_millis(50);

/// How long a smoke check may take before it fails. Generous: a CI runner
/// with a software renderer is slow to open its first window.
pub const SMOKE_TIMEOUT: Duration = Duration::from_secs(120);

/// What a smoke check (`--smoke`) waits for before it quits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Smoke {
    /// The lines the bots' moves must add to the log (with the board drawn)
    /// first.
    pub log_lines: usize,
    /// The time allowed; past it the check fails.
    pub timeout: Duration,
}

/// What the program was asked to open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Print the usage text.
    Help,
    /// A new game held in memory.
    Memory(Config, Options),
    /// A new game saved in a directory that must not exist yet.
    Create(PathBuf, Config, Options),
    /// The game saved in a directory.
    Load(PathBuf, Options),
    /// A start-up check: a bots-only game in memory, played until `Smoke`
    /// is satisfied, then the program quits.
    Smoke(Config, Options, Smoke),
}

/// What `argv` (without the program name) asks for, with `seed` used when
/// no `--seed` is given.
///
/// A `-psn_…` process serial number, which macOS's Finder may add when it
/// opens the app (on a first, quarantined launch), is ignored: no option
/// starts with it.
///
/// # Errors
///
/// A usage error naming the problem.
pub fn parse(argv: &[String], seed: u64) -> Result<Launch, args::UsageError> {
    let argv: Vec<String> = argv
        .iter()
        .filter(|a| !a.starts_with("-psn_"))
        .cloned()
        .collect();
    let (argv, delay) = take_delay(&argv)?;
    let (argv, smoke) = take_smoke(&argv);
    let mut launch = if smoke {
        parse_smoke(&argv)?
    } else {
        parse_shared(&argv, seed)?
    };
    if let (
        Some(delay),
        Launch::Memory(_, opts)
        | Launch::Create(_, _, opts)
        | Launch::Load(_, opts)
        | Launch::Smoke(_, opts, _),
    ) = (delay, &mut launch)
    {
        opts.bot_delay = delay;
    }
    Ok(launch)
}

/// Takes `--smoke` out of `argv`, saying whether it was there.
fn take_smoke(argv: &[String]) -> (Vec<String>, bool) {
    let rest: Vec<String> = argv.iter().filter(|a| *a != "--smoke").cloned().collect();
    let smoke = rest.len() != argv.len();
    (rest, smoke)
}

/// A smoke check: `watch`'s bots-only game on [`SMOKE_SEED`] unless
/// `--seed` says otherwise. It takes no command and no `--save`.
fn parse_smoke(argv: &[String]) -> Result<Launch, args::UsageError> {
    let refuse = |why: &str| args::UsageError(format!("--smoke {why}"));
    if let Some(command) = argv.first().filter(|a| !a.starts_with('-')) {
        return Err(refuse(&format!("is a check of its own; drop {command:?}")));
    }
    let watch: Vec<String> = std::iter::once("watch".to_owned())
        .chain(argv.iter().cloned())
        .collect();
    match args::parse(&watch) {
        Ok(Invocation::Watch(watch)) => Ok(Launch::Smoke(
            watch.config(SMOKE_SEED),
            Options {
                bot_delay: SMOKE_DELAY,
                max_turns: Some(watch.max_turns),
                saved_in: None,
            },
            Smoke {
                log_lines: SMOKE_LOG_LINES,
                timeout: SMOKE_TIMEOUT,
            },
        )),
        Ok(_) => Err(refuse("takes only --seed N, --players N and --delay MS")),
        Err(e) => Err(refuse(&format!(
            "takes only --seed N, --players N and --delay MS: {}",
            e.0
        ))),
    }
}

/// Takes `--delay MS` out of `argv`: the window accepts it for every game,
/// the terminal game's parser only for `watch`.
fn take_delay(argv: &[String]) -> Result<(Vec<String>, Option<Duration>), args::UsageError> {
    let mut rest = Vec::new();
    let mut delay = None;
    let mut it = argv.iter();
    while let Some(arg) = it.next() {
        if arg == "--delay" {
            let ms: u64 = it
                .next()
                .and_then(|v| v.parse().ok())
                .ok_or_else(|| args::UsageError("--delay needs a number of milliseconds".into()))?;
            delay = Some(Duration::from_millis(ms));
        } else {
            rest.push(arg.clone());
        }
    }
    Ok((rest, delay))
}

fn parse_shared(argv: &[String], seed: u64) -> Result<Launch, args::UsageError> {
    Ok(match args::parse(argv)? {
        Invocation::Help => Launch::Help,
        Invocation::New(new) => {
            let config = new.config(seed);
            let opts = Options {
                bot_delay: BOT_DELAY,
                max_turns: None,
                saved_in: new.save.clone(),
            };
            match new.save {
                Some(dir) => Launch::Create(dir, config, opts),
                None => Launch::Memory(config, opts),
            }
        }
        Invocation::Load { dir, .. } => Launch::Load(
            dir.clone(),
            Options {
                bot_delay: BOT_DELAY,
                max_turns: None,
                saved_in: Some(dir),
            },
        ),
        Invocation::Watch(watch) => Launch::Memory(
            watch.config(seed),
            Options {
                bot_delay: WATCH_DELAY,
                max_turns: Some(watch.max_turns),
                saved_in: None,
            },
        ),
    })
}

/// A game ready to play: in memory or in a Relvar database on disk.
// Built once at start-up and moved straight into the window, so the size
// difference between the engines costs nothing worth a box.
#[allow(clippy::large_enum_variant)]
pub enum Opened {
    /// In memory.
    Memory(Game<InMemoryEngine>, Options),
    /// Saved on disk.
    Saved(Game<PersistentEngine>, Options),
    /// A smoke check's game, in memory.
    Smoke(Game<InMemoryEngine>, Options, Smoke),
}

/// Opens the game `launch` asks for (`None` for [`Launch::Help`]).
///
/// # Errors
///
/// A bad save directory (see [`app::create_saved`] and [`app::load_saved`])
/// or an engine fault.
pub fn open(launch: Launch) -> Result<Option<Opened>> {
    Ok(match launch {
        Launch::Help => None,
        Launch::Memory(config, opts) => Some(Opened::Memory(Game::new_in_memory(&config)?, opts)),
        Launch::Create(dir, config, opts) => {
            Some(Opened::Saved(app::create_saved(&dir, &config)?, opts))
        }
        Launch::Load(dir, opts) => Some(Opened::Saved(app::load_saved(&dir)?, opts)),
        Launch::Smoke(config, opts, smoke) => {
            Some(Opened::Smoke(Game::new_in_memory(&config)?, opts, smoke))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use isles::SeatKind;

    fn argv(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn no_arguments_start_one_human_against_three_bots_in_memory() {
        let Launch::Memory(config, opts) = parse(&[], 9).unwrap() else {
            panic!("expected an in-memory game");
        };
        assert_eq!(config.seed, 9);
        assert_eq!(config.seats.len(), 4);
        assert_eq!(config.seats[0].kind, SeatKind::Human);
        assert_eq!(opts.bot_delay, BOT_DELAY);
        assert_eq!(opts.max_turns, None);
    }

    #[test]
    fn regression_finder_psn_argument_is_ignored() {
        // A Finder launch of the .app may pass `-psn_0_…`; once it was an
        // "unexpected argument", and the game quit before opening a window.
        let alone = parse(&argv("-psn_0_12345"), 9).unwrap();
        assert_eq!(alone, parse(&[], 9).unwrap());
        let with_seed = parse(&argv("-psn_0_12345 --seed 3"), 9).unwrap();
        assert_eq!(with_seed, parse(&argv("--seed 3"), 9).unwrap());
    }

    #[test]
    fn flags_are_the_terminal_games() {
        let launch = parse(
            &argv("--seed 42 --players Ada:human,Bo:human,Rook:bot --save g"),
            1,
        )
        .unwrap();
        let Launch::Create(dir, config, opts) = launch else {
            panic!("expected a saved game");
        };
        assert_eq!(dir, PathBuf::from("g"));
        assert_eq!(config.seed, 42);
        assert_eq!(config.seats.len(), 3);
        assert_eq!(opts.saved_in, Some(PathBuf::from("g")));
        assert_eq!(
            parse(&argv("load g"), 1).unwrap(),
            Launch::Load(
                PathBuf::from("g"),
                Options {
                    bot_delay: BOT_DELAY,
                    max_turns: None,
                    saved_in: Some(PathBuf::from("g")),
                }
            )
        );
        assert_eq!(parse(&argv("--help"), 1).unwrap(), Launch::Help);
        assert!(parse(&argv("--players 1"), 1).is_err());
        assert!(USAGE.contains("tuple-isles-gui load DIR"));
    }

    #[test]
    fn watch_is_bots_only_with_a_turn_limit_and_a_pace() {
        let Launch::Memory(config, opts) = parse(&argv("watch --players 3"), 5).unwrap() else {
            panic!("expected an in-memory game");
        };
        assert!(config.seats.iter().all(|s| s.kind == SeatKind::Bot));
        assert_eq!(config.seats.len(), 3);
        assert_eq!(opts.bot_delay, WATCH_DELAY);
        assert_eq!(opts.max_turns, Some(400));
        let Launch::Memory(_, opts) = parse(&argv("watch --delay 50"), 5).unwrap() else {
            panic!("expected an in-memory game");
        };
        assert_eq!(opts.bot_delay, Duration::from_millis(50));
        let Launch::Load(_, opts) = parse(&argv("load g --delay 0"), 5).unwrap() else {
            panic!("expected a saved game");
        };
        assert_eq!(opts.bot_delay, Duration::ZERO);
        assert!(parse(&argv("--delay soon"), 5).is_err());
        assert!(parse(&argv("--delay"), 5).is_err());
    }

    #[test]
    fn smoke_is_a_seeded_bots_only_game_that_quits_after_a_few_moves() {
        let Launch::Smoke(config, opts, smoke) = parse(&argv("--smoke"), 9).unwrap() else {
            panic!("expected a smoke check");
        };
        // The clock's seed is ignored: every run checks the same island.
        assert_eq!(config.seed, SMOKE_SEED);
        assert_eq!(config.seats.len(), 4);
        assert!(config.seats.iter().all(|s| s.kind == SeatKind::Bot));
        assert_eq!(opts.bot_delay, SMOKE_DELAY);
        assert_eq!(opts.saved_in, None);
        assert_eq!(
            smoke,
            Smoke {
                log_lines: SMOKE_LOG_LINES,
                timeout: SMOKE_TIMEOUT,
            }
        );
        assert!(smoke.log_lines > 0);
        assert!(USAGE.contains("--smoke"));
    }

    #[test]
    fn smoke_takes_a_seed_a_player_count_and_a_delay_anywhere() {
        let Launch::Smoke(config, opts, _) =
            parse(&argv("--seed 5 --smoke --players 2 --delay 0"), 9).unwrap()
        else {
            panic!("expected a smoke check");
        };
        assert_eq!(config.seed, 5);
        assert_eq!(config.seats.len(), 2);
        assert_eq!(opts.bot_delay, Duration::ZERO);
    }

    #[test]
    fn smoke_refuses_commands_and_saves() {
        for line in [
            "--smoke load g",
            "--smoke watch",
            "new --smoke",
            "--smoke --save g",
            "--smoke --players Ada:human,Rook:bot",
        ] {
            let err = parse(&argv(line), 1).expect_err(line);
            assert!(err.to_string().contains("--smoke"), "{line}: {err}");
        }
    }

    #[test]
    fn opening_a_smoke_check_opens_an_in_memory_game() {
        let launch = parse(&argv("--smoke"), 1).unwrap();
        assert!(matches!(open(launch).unwrap(), Some(Opened::Smoke(..))));
    }

    #[test]
    fn opening_creates_loads_and_refuses_as_the_terminal_game_does() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("game");
        assert!(open(Launch::Help).unwrap().is_none());
        let Launch::Create(d, config, opts) =
            parse(&argv(&format!("--seed 3 --save {}", dir.display())), 1).unwrap()
        else {
            panic!("expected a saved game");
        };
        assert!(matches!(
            open(Launch::Create(d.clone(), config.clone(), opts.clone())).unwrap(),
            Some(Opened::Saved(..))
        ));
        let again = open(Launch::Create(d.clone(), config.clone(), opts.clone()));
        assert!(
            again
                .err()
                .unwrap()
                .to_string()
                .contains("already holds a game")
        );
        assert!(matches!(
            open(Launch::Load(d, opts.clone())).unwrap(),
            Some(Opened::Saved(..))
        ));
        assert!(open(Launch::Load(tmp.path().join("nothing"), opts.clone())).is_err());
        assert!(matches!(
            open(Launch::Memory(config, opts)).unwrap(),
            Some(Opened::Memory(..))
        ));
    }
}
