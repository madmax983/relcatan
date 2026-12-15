//! Command-line arguments, parsed by hand.

use std::fmt;
use std::path::PathBuf;

use isles::{Config, Seat, SeatKind};

/// Names given to bots when the command line does not name them.
pub const BOT_NAMES: [&str; 4] = ["Rook", "Wren", "Finch", "Heron"];

/// The usage text printed by `--help`.
pub const USAGE: &str = "\
Tuple Isles: a hex-island trading and building game whose whole state lives in Relvar.

USAGE:
    tuple-isles [new] [--seed N] [--players LIST] [--save DIR] [--no-color]
    tuple-isles load DIR [--no-color]
    tuple-isles watch [--seed N] [--players N] [--delay MS] [--max-turns N] [--no-color]
    tuple-isles help | --help

COMMANDS:
    new      Start a new game (the default). One human \"You\" against three bots
             unless --players says otherwise.
    load     Resume a game saved with --save.
    watch    Bots only: watch a whole game play out, then see the final scores.

OPTIONS:
    --seed N          Seed the island, the charter deck and every roll (default: the clock).
    --players LIST    Seats in turn order, e.g. \"Ada:human,Rook:bot,Wren:bot\" (2 to 4).
                      With watch, the number of bots instead (default 4).
    --save DIR        Keep the game in a Relvar database in DIR; every move is durable.
    --delay MS        With watch, pause this long after each bot move (default 0).
    --max-turns N     With watch, give up after this many turns (default 400).
    --no-color        Plain text (also when NO_COLOR is set or stdout is not a terminal).

Type 'help' at the game prompt for the in-game commands.";

/// What the program was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Invocation {
    /// Start a new game.
    New(NewGame),
    /// Resume a saved game.
    Load {
        /// Where it is saved.
        dir: PathBuf,
        /// Whether `--no-color` was given.
        no_color: bool,
    },
    /// Watch bots play.
    Watch(Watch),
    /// Print the usage text.
    Help,
}

/// Settings of `tuple-isles new`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewGame {
    /// The seed, if given.
    pub seed: Option<u64>,
    /// The seats, in turn order.
    pub seats: Vec<Seat>,
    /// Where to save the game, if anywhere.
    pub save: Option<PathBuf>,
    /// Whether `--no-color` was given.
    pub no_color: bool,
}

impl NewGame {
    /// The game configuration, with `fallback_seed` used when no seed was given.
    #[must_use]
    pub fn config(&self, fallback_seed: u64) -> Config {
        Config {
            seed: self.seed.unwrap_or(fallback_seed),
            seats: self.seats.clone(),
        }
    }
}

/// Settings of `tuple-isles watch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Watch {
    /// The seed, if given.
    pub seed: Option<u64>,
    /// How many bots play (2 to 4).
    pub players: usize,
    /// Pause after each bot move, in milliseconds.
    pub delay_ms: u64,
    /// Turn limit.
    pub max_turns: u32,
    /// Whether `--no-color` was given.
    pub no_color: bool,
}

impl Watch {
    /// The game configuration, with `fallback_seed` used when no seed was given.
    #[must_use]
    pub fn config(&self, fallback_seed: u64) -> Config {
        Config {
            seed: self.seed.unwrap_or(fallback_seed),
            seats: BOT_NAMES
                .iter()
                .take(self.players)
                .map(|n| Seat::bot(*n))
                .collect(),
        }
    }
}

/// A command line that cannot be understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} (try --help)", self.0)
    }
}

impl std::error::Error for UsageError {}

fn err<T>(msg: impl Into<String>) -> Result<T, UsageError> {
    Err(UsageError(msg.into()))
}

/// The default seats: one human called "You" and three bots.
#[must_use]
pub fn default_seats() -> Vec<Seat> {
    let mut seats = vec![Seat::human("You")];
    seats.extend(BOT_NAMES.iter().take(3).map(|n| Seat::bot(*n)));
    seats
}

/// Parses a seat list such as `"Ada:human,Rook:bot"`. A seat without a kind
/// is human. Names must be distinct (ignoring case) so they can be typed.
///
/// # Errors
///
/// A [`UsageError`] naming the problem.
pub fn parse_seats(text: &str) -> Result<Vec<Seat>, UsageError> {
    let mut seats: Vec<Seat> = Vec::new();
    for part in text.split(',') {
        let (name, kind) = match part.split_once(':') {
            Some((name, kind)) => (name.trim(), parse_kind(kind.trim())?),
            None => (part.trim(), SeatKind::Human),
        };
        if name.is_empty() {
            return err(format!("empty player name in {text:?}"));
        }
        if name.chars().any(char::is_whitespace) {
            return err(format!("player name {name:?} must be one word"));
        }
        if name.parse::<i64>().is_ok() {
            return err(format!(
                "player name {name:?} cannot be a number (numbers at the prompt are counts and ids)"
            ));
        }
        if seats.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
            return err(format!("two players are called {name:?}"));
        }
        seats.push(Seat {
            name: name.to_string(),
            kind,
        });
    }
    if !(Config::MIN_SEATS..=Config::MAX_SEATS).contains(&seats.len()) {
        return err(format!(
            "{} players: a game needs {} to {}",
            seats.len(),
            Config::MIN_SEATS,
            Config::MAX_SEATS
        ));
    }
    Ok(seats)
}

fn parse_kind(text: &str) -> Result<SeatKind, UsageError> {
    match text.to_ascii_lowercase().as_str() {
        "human" | "h" | "person" => Ok(SeatKind::Human),
        "bot" | "b" | "ai" | "computer" => Ok(SeatKind::Bot),
        other => err(format!("unknown seat kind {other:?} (use human or bot)")),
    }
}

fn number<T: std::str::FromStr>(flag: &str, value: Option<&String>) -> Result<T, UsageError> {
    let Some(value) = value else {
        return err(format!("{flag} needs a value"));
    };
    value
        .parse()
        .map_err(|_| UsageError(format!("{flag} expects a number, not {value:?}")))
}

fn value<'a>(flag: &str, value: Option<&'a String>) -> Result<&'a String, UsageError> {
    value.ok_or_else(|| UsageError(format!("{flag} needs a value")))
}

/// Parses the arguments after the program name.
///
/// # Errors
///
/// A [`UsageError`] for an unknown command or flag, or a bad value.
pub fn parse(args: &[String]) -> Result<Invocation, UsageError> {
    let (command, rest) = match args.first().map(String::as_str) {
        Some("new") => ("new", &args[1..]),
        Some("load") => ("load", &args[1..]),
        Some("watch") => ("watch", &args[1..]),
        Some("help" | "--help" | "-h") => return Ok(Invocation::Help),
        Some(other) if !other.starts_with('-') => return err(format!("unknown command {other:?}")),
        _ => ("new", args),
    };
    if rest.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(Invocation::Help);
    }
    match command {
        "load" => parse_load(rest),
        "watch" => parse_watch(rest),
        _ => parse_new(rest),
    }
}

fn parse_new(args: &[String]) -> Result<Invocation, UsageError> {
    let mut game = NewGame {
        seed: None,
        seats: default_seats(),
        save: None,
        no_color: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--seed" => game.seed = Some(number("--seed", it.next())?),
            "--players" => game.seats = parse_seats(value("--players", it.next())?)?,
            "--save" => game.save = Some(PathBuf::from(value("--save", it.next())?)),
            "--no-color" | "--no-colour" => game.no_color = true,
            other => return err(format!("unexpected argument {other:?}")),
        }
    }
    Ok(Invocation::New(game))
}

fn parse_load(args: &[String]) -> Result<Invocation, UsageError> {
    let mut dir = None;
    let mut no_color = false;
    for arg in args {
        match arg.as_str() {
            "--no-color" | "--no-colour" => no_color = true,
            flag if flag.starts_with("--") => return err(format!("unexpected argument {flag:?}")),
            path if dir.is_none() => dir = Some(PathBuf::from(path)),
            other => return err(format!("unexpected argument {other:?}")),
        }
    }
    let Some(dir) = dir else {
        return err("load needs the directory of a saved game");
    };
    Ok(Invocation::Load { dir, no_color })
}

fn parse_watch(args: &[String]) -> Result<Invocation, UsageError> {
    let mut watch = Watch {
        seed: None,
        players: 4,
        delay_ms: 0,
        max_turns: 400,
        no_color: false,
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--seed" => watch.seed = Some(number("--seed", it.next())?),
            "--players" => watch.players = number("--players", it.next())?,
            "--delay" => watch.delay_ms = number("--delay", it.next())?,
            "--max-turns" => watch.max_turns = number("--max-turns", it.next())?,
            "--no-color" | "--no-colour" => watch.no_color = true,
            other => return err(format!("unexpected argument {other:?}")),
        }
    }
    if !(Config::MIN_SEATS..=Config::MAX_SEATS).contains(&watch.players) {
        return err(format!(
            "watch needs {} to {} players, not {}",
            Config::MIN_SEATS,
            Config::MAX_SEATS,
            watch.players
        ));
    }
    if watch.max_turns == 0 {
        return err("--max-turns must be at least 1");
    }
    Ok(Invocation::Watch(watch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_string).collect()
    }

    #[test]
    fn no_arguments_start_a_default_game() {
        let Invocation::New(game) = parse(&[]).unwrap() else {
            panic!("expected new")
        };
        assert_eq!(game.seed, None);
        assert_eq!(game.seats.len(), 4);
        assert_eq!(game.seats[0], Seat::human("You"));
        assert!(game.seats[1..].iter().all(|s| s.kind == SeatKind::Bot));
        assert_eq!(game.config(9).seed, 9);
    }

    #[test]
    fn new_accepts_every_flag_in_any_order() {
        let parsed = parse(&args(
            "new --no-color --save /tmp/x --players Ada:human,Rook:bot --seed 42",
        ))
        .unwrap();
        assert_eq!(
            parsed,
            Invocation::New(NewGame {
                seed: Some(42),
                seats: vec![Seat::human("Ada"), Seat::bot("Rook")],
                save: Some(PathBuf::from("/tmp/x")),
                no_color: true,
            })
        );
        assert_eq!(parse(&args("--seed 3")).unwrap(), {
            let Invocation::New(mut g) = parse(&[]).unwrap() else {
                panic!()
            };
            g.seed = Some(3);
            Invocation::New(g)
        });
    }

    #[test]
    fn seat_lists() {
        let seats = parse_seats("Ada, Bob:BOT ,Cy:h").unwrap();
        assert_eq!(
            seats,
            vec![Seat::human("Ada"), Seat::bot("Bob"), Seat::human("Cy")]
        );
        assert!(parse_seats("Ada").is_err(), "one seat is too few");
        assert!(parse_seats("a,b,c,d,e").is_err(), "five seats are too many");
        assert!(parse_seats("Ada,ada").is_err(), "duplicate names");
        assert!(parse_seats("Ada:wizard,Bob").is_err(), "unknown kind");
        assert!(parse_seats("Ada,,Bob").is_err(), "empty name");
        assert!(parse_seats("Ada,7").is_err(), "numeric name");
    }

    #[test]
    fn load_needs_a_directory() {
        assert_eq!(
            parse(&args("load saves/one --no-color")).unwrap(),
            Invocation::Load {
                dir: PathBuf::from("saves/one"),
                no_color: true
            }
        );
        assert!(parse(&args("load")).is_err());
        assert!(parse(&args("load a b")).is_err());
        assert!(parse(&args("load a --seed 3")).is_err());
    }

    #[test]
    fn watch_flags() {
        let Invocation::Watch(w) = parse(&args(
            "watch --seed 5 --players 3 --delay 10 --max-turns 50",
        ))
        .unwrap() else {
            panic!("expected watch")
        };
        assert_eq!(
            (w.seed, w.players, w.delay_ms, w.max_turns),
            (Some(5), 3, 10, 50)
        );
        let config = w.config(0);
        assert_eq!(config.seats.len(), 3);
        assert!(config.seats.iter().all(|s| s.kind == SeatKind::Bot));
        assert!(parse(&args("watch --players 1")).is_err());
        assert!(parse(&args("watch --players 5")).is_err());
        assert!(parse(&args("watch --delay soon")).is_err());
        assert!(parse(&args("watch --max-turns 0")).is_err());
    }

    #[test]
    fn help_and_errors() {
        assert_eq!(parse(&args("help")).unwrap(), Invocation::Help);
        assert_eq!(parse(&args("--help")).unwrap(), Invocation::Help);
        assert_eq!(parse(&args("watch -h")).unwrap(), Invocation::Help);
        assert!(parse(&args("fly")).is_err());
        assert!(parse(&args("--seed")).is_err());
        assert!(parse(&args("--seed x")).is_err());
        assert!(parse(&args("--bogus")).is_err());
        let e = parse(&args("--bogus")).unwrap_err();
        assert!(e.to_string().contains("--help"));
    }
}
