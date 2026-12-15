//! What a player types at the prompt, parsed into a [`Command`].
//!
//! Parsing is purely textual: whether a corner exists or a move is legal is
//! for the game to decide. Resource names accept any unique prefix
//! ([`Resource::parse`]).

use std::fmt;

use isles::{Bundle, EdgeId, Resource, TileId, VertexId};

/// One line of input, understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// A blank line.
    Nothing,
    /// The command reference.
    Help,
    /// What things cost.
    Costs,
    /// Draw the island.
    Board(BoardMode),
    /// The acting player's hand, charters and pieces.
    Hand,
    /// The score table.
    Scores,
    /// The numbered list of legal moves (the first [`MOVES_SHOWN`] unless
    /// `all`).
    Moves {
        /// List every move, however many.
        all: bool,
    },
    /// Perform move number `n` of the list (1-based).
    Pick(usize),
    /// Roll the dice.
    Roll,
    /// Build an outpost.
    BuildOutpost(VertexId),
    /// Build a causeway.
    BuildCauseway(EdgeId),
    /// Upgrade an outpost to a citadel.
    Upgrade(VertexId),
    /// Buy a charter.
    Buy,
    /// Play a warden.
    PlayWarden,
    /// Play a surveyor.
    PlaySurveyor,
    /// Play a bounty for two resources.
    PlayBounty(Resource, Resource),
    /// Play a decree on a resource.
    PlayDecree(Resource),
    /// Trade with the bank at the best rate, once or several times.
    Trade {
        /// Handed over.
        give: Resource,
        /// Received.
        get: Resource,
        /// How many cards of `give` the player said, if they gave a count.
        give_count: Option<u32>,
        /// How many cards of `get` the player said, if they gave a count.
        get_count: Option<u32>,
    },
    /// Offer a trade to another player.
    Offer {
        /// The other player's name (or a unique prefix), resolved by the
        /// session; `None` when the offer starts with a count instead.
        to: Option<String>,
        /// What the proposer gives.
        give: Bundle,
        /// What the proposer asks for.
        get: Bundle,
    },
    /// Discard cards after a 7.
    Discard(Bundle),
    /// Move the storm, raiding `victim` (a player's name or unique prefix) if given.
    Storm {
        /// Where the storm goes.
        tile: TileId,
        /// Whom to raid.
        victim: Option<String>,
    },
    /// End the turn.
    End,
    /// The last `n` lines of the game log.
    Log(usize),
    /// Every relvar with its cardinality.
    Relvars,
    /// Print one relvar as a table.
    Query(String),
    /// Leave the game.
    Quit,
}

/// Which ids `board` prints besides the highlighted legal spots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardMode {
    /// Only the ids of legal spots.
    Plain,
    /// Every corner id.
    Corners,
    /// Every free side id.
    Sides,
}

/// Input that is not a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError(pub String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ParseError {}

fn fail<T>(msg: impl Into<String>) -> Result<T, ParseError> {
    Err(ParseError(msg.into()))
}

/// How many log lines `log` shows without a count.
pub const DEFAULT_LOG_LINES: usize = 12;

/// How many moves `moves` lists before summarising the rest (`moves all`
/// lists every one).
pub const MOVES_SHOWN: usize = 40;

/// Parses a resource name or unique prefix.
///
/// # Errors
///
/// A [`ParseError`] listing the resources.
pub fn resource(word: &str) -> Result<Resource, ParseError> {
    Resource::parse(word).ok_or_else(|| {
        ParseError(format!(
            "{word:?} is not a resource (timber, clay, salt, grain, copper; a prefix will do)"
        ))
    })
}

fn id(word: Option<&str>, what: &str, usage: &str) -> Result<i64, ParseError> {
    let Some(word) = word else {
        return fail(format!("which {what}? usage: {usage}"));
    };
    word.trim_start_matches('#')
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(|| ParseError(format!("{word:?} is not a {what} number; usage: {usage}")))
}

fn no_more(words: &[&str], usage: &str) -> Result<(), ParseError> {
    if words.is_empty() {
        Ok(())
    } else {
        fail(format!("unexpected {:?}; usage: {usage}", words.join(" ")))
    }
}

/// Parses a bundle such as `2 clay 1 salt`, `clay, 2 grain` or `3 tim`.
/// A resource without a count means one; repeated resources add up.
///
/// # Errors
///
/// A [`ParseError`] for a bad word, a count without a resource or an empty bundle.
pub fn bundle(words: &[&str]) -> Result<Bundle, ParseError> {
    let mut out = Bundle::EMPTY;
    let mut count: Option<u32> = None;
    for raw in words {
        let word = raw.trim_matches(',');
        if word.is_empty() || word.eq_ignore_ascii_case("and") {
            continue;
        }
        if let Ok(n) = word.parse::<u32>() {
            if count.is_some() {
                return fail(format!("two counts in a row before {word:?}"));
            }
            if n == 0 || n > 99 {
                return fail(format!("{n} is not a sensible count"));
            }
            count = Some(n);
            continue;
        }
        let r = resource(word)?;
        out[r] += count.take().unwrap_or(1);
    }
    if let Some(n) = count {
        return fail(format!("{n} of what? name a resource after the count"));
    }
    if out.is_empty() {
        return fail("name at least one card, e.g. \"2 clay 1 salt\"");
    }
    Ok(out)
}

/// Parses one line of input.
///
/// # Errors
///
/// A [`ParseError`] explaining what was expected.
pub fn parse(line: &str) -> Result<Command, ParseError> {
    let lower = line.trim().to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let Some((&head, rest)) = words.split_first() else {
        return Ok(Command::Nothing);
    };
    if let Ok(n) = head.parse::<usize>() {
        no_more(rest, "<move number>")?;
        if n == 0 {
            return fail("moves are numbered from 1; type 'moves' to list them");
        }
        return Ok(Command::Pick(n));
    }
    let simple = |cmd: Command| no_more(rest, head).map(|()| cmd);
    match head {
        "help" | "?" => simple(Command::Help),
        "costs" | "cost" | "prices" => simple(Command::Costs),
        "board" | "b" | "map" => match rest {
            [] => Ok(Command::Board(BoardMode::Plain)),
            ["ids" | "id" | "corners" | "c"] => Ok(Command::Board(BoardMode::Corners)),
            ["sides" | "s"] => Ok(Command::Board(BoardMode::Sides)),
            _ => fail("usage: board [corners|sides]"),
        },
        "hand" | "h" | "cards" => simple(Command::Hand),
        "scores" | "s" | "score" | "status" => simple(Command::Scores),
        "moves" | "m" | "legal" => match rest {
            [] => Ok(Command::Moves { all: false }),
            ["all" | "a"] => Ok(Command::Moves { all: true }),
            _ => fail("usage: moves [all]"),
        },
        "roll" | "r" => simple(Command::Roll),
        "build" => parse_build(rest),
        "causeway" => Ok(Command::BuildCauseway(EdgeId(id(
            rest.first().copied(),
            "side",
            "causeway <side>",
        )?))),
        "outpost" => Ok(Command::BuildOutpost(VertexId(id(
            rest.first().copied(),
            "corner",
            "outpost <corner>",
        )?))),
        "upgrade" | "citadel" => {
            let usage = "upgrade <corner>";
            let v = id(rest.first().copied(), "corner", usage)?;
            no_more(&rest[1..], usage)?;
            Ok(Command::Upgrade(VertexId(v)))
        }
        "buy" => match rest {
            [] | ["charter"] => Ok(Command::Buy),
            _ => fail("usage: buy"),
        },
        "play" => parse_play(rest),
        "trade" => parse_trade(rest),
        "offer" => parse_offer(rest),
        "discard" => Ok(Command::Discard(bundle(rest)?)),
        "storm" | "move" => parse_storm(rest),
        "end" | "e" | "done" | "pass" => simple(Command::End),
        "log" | "l" => match rest {
            [] => Ok(Command::Log(DEFAULT_LOG_LINES)),
            [n] => n
                .parse()
                .ok()
                .filter(|n| *n > 0)
                .map(Command::Log)
                .ok_or_else(|| ParseError(format!("usage: log [n], not log {n}"))),
            _ => fail("usage: log [n]"),
        },
        "relvars" | "rv" | "tables" => simple(Command::Relvars),
        "query" | "show" => match rest {
            [name] => Ok(Command::Query(name.to_ascii_uppercase())),
            [] => fail("usage: query <RELVAR> (type 'relvars' for the names)"),
            _ => fail("usage: query <RELVAR> (one relvar name)"),
        },
        "quit" | "q" | "exit" => simple(Command::Quit),
        other => fail(format!(
            "unknown command {other:?}; type 'help' for the list"
        )),
    }
}

fn parse_build(rest: &[&str]) -> Result<Command, ParseError> {
    let usage = "build outpost <corner> | build causeway <side> | build citadel <corner>";
    let Some((&what, args)) = rest.split_first() else {
        return fail(format!("build what? usage: {usage}"));
    };
    let target = args.first().copied();
    if args.len() > 1 {
        return no_more(&args[1..], usage).map(|()| Command::Nothing);
    }
    match what {
        "outpost" | "o" => Ok(Command::BuildOutpost(VertexId(id(
            target, "corner", usage,
        )?))),
        "causeway" | "c" => Ok(Command::BuildCauseway(EdgeId(id(target, "side", usage)?))),
        "citadel" => Ok(Command::Upgrade(VertexId(id(target, "corner", usage)?))),
        other => fail(format!("cannot build {other:?}; usage: {usage}")),
    }
}

fn parse_play(rest: &[&str]) -> Result<Command, ParseError> {
    let usage = "play warden | play surveyor | play bounty <res> <res> | play decree <res>";
    match rest {
        ["warden" | "w"] => Ok(Command::PlayWarden),
        ["surveyor" | "s"] => Ok(Command::PlaySurveyor),
        ["bounty" | "b", "2", a] => {
            let r = resource(a)?;
            Ok(Command::PlayBounty(r, r))
        }
        ["bounty" | "b", a, b] => Ok(Command::PlayBounty(resource(a)?, resource(b)?)),
        ["bounty" | "b", ..] => fail("usage: play bounty <res> <res>, e.g. play bounty clay salt"),
        ["decree" | "d", r] => Ok(Command::PlayDecree(resource(r)?)),
        ["decree" | "d", ..] => fail("usage: play decree <res>, e.g. play decree grain"),
        ["monument" | "m", ..] => {
            fail("monuments are never played: each is a hidden victory point")
        }
        _ => fail(format!("usage: {usage}")),
    }
}

fn parse_trade(rest: &[&str]) -> Result<Command, ParseError> {
    let usage = "trade [<n>] <give-res> for [<m>] <get-res>, e.g. trade clay for copper \
                 or trade 8 clay for 2 copper";
    let Some(split) = rest.iter().position(|w| *w == "for") else {
        return fail(format!("usage: {usage}"));
    };
    let side = |words: &[&str]| -> Result<(Option<u32>, Resource), ParseError> {
        match words {
            [r] => Ok((None, resource(r)?)),
            [n, r] => {
                let n = n
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=99).contains(n))
                    .ok_or_else(|| ParseError(format!("{n:?} is not a count; usage: {usage}")))?;
                Ok((Some(n), resource(r)?))
            }
            _ => fail(format!("usage: {usage}")),
        }
    };
    let (give_count, give) = side(&rest[..split])?;
    let (get_count, get) = side(&rest[split + 1..])?;
    Ok(Command::Trade {
        give,
        get,
        give_count,
        get_count,
    })
}

fn parse_offer(rest: &[&str]) -> Result<Command, ParseError> {
    let usage = "offer <player> <bundle> for <bundle>, e.g. offer Rook 1 clay 1 salt for 2 grain";
    let Some((&first, tail)) = rest.split_first() else {
        return fail(format!("usage: {usage}"));
    };
    // Players are named, never numbered: a leading number is a count, and
    // the session decides whom an offer without a name goes to.
    let (to, deal) = if first.parse::<u32>().is_ok() {
        (None, rest)
    } else {
        (Some(first.to_string()), tail)
    };
    let Some(split) = deal.iter().position(|w| *w == "for") else {
        return fail(format!("missing \"for\"; usage: {usage}"));
    };
    let give = bundle(&deal[..split])
        .map_err(|e| ParseError(format!("what you give: {e}; usage: {usage}")))?;
    let get = bundle(&deal[split + 1..])
        .map_err(|e| ParseError(format!("what you ask for: {e}; usage: {usage}")))?;
    Ok(Command::Offer { to, give, get })
}

fn parse_storm(rest: &[&str]) -> Result<Command, ParseError> {
    let usage = "storm <hex> [<player>]";
    let rest = match rest {
        ["storm", tail @ ..] => tail,
        other => other,
    };
    let tile = TileId(id(rest.first().copied(), "hex", usage)?);
    match rest.get(1..).unwrap_or_default() {
        [] => Ok(Command::Storm { tile, victim: None }),
        [victim] if victim.parse::<i64>().is_ok() => fail(format!(
            "name the player to raid, not a number: e.g. storm {tile} Rook; usage: {usage}"
        )),
        [victim] => Ok(Command::Storm {
            tile,
            victim: Some((*victim).to_string()),
        }),
        more => no_more(more, usage).map(|()| Command::Nothing),
    }
}

/// The in-game command reference.
pub const HELP: &str = "\
Looking around
  board (b)           the island (ids of your legal spots are highlighted)
  board corners|sides the island with every corner id (also: board ids) or side id
  hand (h)            your cards, charters, pieces left and bank rates
  scores (s)          points, cards, awards, deck and dice
  moves (m)           numbered legal moves; type a number to make that move
  moves all           every legal move, however many
  costs               what everything costs
  log [n]             the last n lines of the game log
Playing
  roll (r)            roll the dice
  build outpost <corner>       build causeway <side>
  upgrade <corner>             turn your outpost there into a citadel
  buy                          buy a charter
  play warden | play surveyor | play bounty <res> <res> | play decree <res>
  trade <res> for <res>        with the bank, at your best rate (4:1, 3:1 or 2:1);
                               counts repeat it: trade 8 clay for 2 salt at 4:1
  offer <player> <bundle> for <bundle>    e.g. offer Rook 1 clay 1 salt for 2 grain
                               (players by name or a unique prefix; with only
                               one other player the name may be left out);
                               they accept or decline; 3 offers a turn
  discard <bundle>             after a 7, e.g. discard 2 clay 1 salt
  storm <hex> [<name>]         move the storm and raid someone with a building there
  end (e)             end your turn
Relvar
  relvars             every relvar of the game database with its cardinality
  query <RELVAR>      print a relvar as a table (e.g. query BUILDING)
  quit (q)            leave (a saved game can be resumed with 'tuple-isles load DIR')
Resources: timber clay salt grain copper (any unique prefix: t, cl, s, g, co).";

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(line: &str) -> Command {
        parse(line).unwrap_or_else(|e| panic!("{line:?}: {e}"))
    }

    fn bad(line: &str) -> String {
        match parse(line) {
            Ok(c) => panic!("{line:?} parsed as {c:?}"),
            Err(e) => e.0,
        }
    }

    #[test]
    fn blank_lines_do_nothing() {
        assert_eq!(ok(""), Command::Nothing);
        assert_eq!(ok("   "), Command::Nothing);
    }

    #[test]
    fn simple_commands_and_aliases() {
        for (line, cmd) in [
            ("help", Command::Help),
            ("?", Command::Help),
            ("b", Command::Board(BoardMode::Plain)),
            ("board ids", Command::Board(BoardMode::Corners)),
            ("b corners", Command::Board(BoardMode::Corners)),
            ("board sides", Command::Board(BoardMode::Sides)),
            ("BOARD", Command::Board(BoardMode::Plain)),
            ("h", Command::Hand),
            ("hand", Command::Hand),
            ("s", Command::Scores),
            ("m", Command::Moves { all: false }),
            ("moves", Command::Moves { all: false }),
            ("moves all", Command::Moves { all: true }),
            ("m a", Command::Moves { all: true }),
            ("r", Command::Roll),
            ("roll", Command::Roll),
            ("buy", Command::Buy),
            ("buy charter", Command::Buy),
            ("e", Command::End),
            ("end", Command::End),
            ("costs", Command::Costs),
            ("relvars", Command::Relvars),
            ("q", Command::Quit),
            ("quit", Command::Quit),
            ("log", Command::Log(DEFAULT_LOG_LINES)),
            ("log 30", Command::Log(30)),
        ] {
            assert_eq!(ok(line), cmd, "{line}");
        }
    }

    #[test]
    fn move_numbers() {
        assert_eq!(ok("7"), Command::Pick(7));
        assert_eq!(ok(" 12 "), Command::Pick(12));
        assert!(bad("0").contains("numbered from 1"));
        assert!(parse("3 4").is_err());
    }

    #[test]
    fn building() {
        assert_eq!(ok("build outpost 12"), Command::BuildOutpost(VertexId(12)));
        assert_eq!(ok("build causeway 5"), Command::BuildCauseway(EdgeId(5)));
        assert_eq!(ok("build causeway #5"), Command::BuildCauseway(EdgeId(5)));
        assert_eq!(ok("causeway 5"), Command::BuildCauseway(EdgeId(5)));
        assert_eq!(ok("outpost 3"), Command::BuildOutpost(VertexId(3)));
        assert_eq!(ok("upgrade 9"), Command::Upgrade(VertexId(9)));
        assert_eq!(ok("build citadel 9"), Command::Upgrade(VertexId(9)));
        assert!(bad("build").contains("build what"));
        assert!(bad("build outpost").contains("which corner"));
        assert!(bad("build outpost x").contains("not a corner number"));
        assert!(bad("build outpost -3").contains("not a corner number"));
        assert!(bad("build castle 3").contains("cannot build"));
        assert!(parse("build outpost 3 4").is_err());
        assert!(parse("upgrade").is_err());
        assert!(parse("upgrade 3 4").is_err());
    }

    #[test]
    fn charters() {
        assert_eq!(ok("play warden"), Command::PlayWarden);
        assert_eq!(ok("play surveyor"), Command::PlaySurveyor);
        assert_eq!(
            ok("play bounty clay sa"),
            Command::PlayBounty(Resource::Clay, Resource::Salt)
        );
        assert_eq!(
            ok("play bounty 2 grain"),
            Command::PlayBounty(Resource::Grain, Resource::Grain)
        );
        assert_eq!(ok("play decree co"), Command::PlayDecree(Resource::Copper));
        assert!(bad("play bounty clay").contains("usage"));
        assert!(bad("play decree").contains("usage"));
        assert!(
            bad("play decree c").contains("not a resource"),
            "c is ambiguous"
        );
        assert!(bad("play monument").contains("never played"));
        assert!(bad("play").contains("usage"));
        assert!(bad("play joker").contains("usage"));
    }

    #[test]
    fn only_the_games_own_terms_are_commands() {
        assert!(bad("road 5").contains("unknown command"));
        assert!(bad("build road 5").contains("cannot build"));
        assert!(!HELP.contains("road"));
    }

    #[test]
    fn moves_takes_only_all() {
        assert!(bad("moves 3").contains("usage: moves [all]"));
    }

    #[test]
    fn bank_trades() {
        assert_eq!(
            ok("trade clay for copper"),
            Command::Trade {
                give: Resource::Clay,
                get: Resource::Copper,
                give_count: None,
                get_count: None,
            }
        );
        assert_eq!(
            ok("trade 4 t for 1 g"),
            Command::Trade {
                give: Resource::Timber,
                get: Resource::Grain,
                give_count: Some(4),
                get_count: Some(1),
            }
        );
        assert_eq!(
            ok("trade clay for 2 grain"),
            Command::Trade {
                give: Resource::Clay,
                get: Resource::Grain,
                give_count: None,
                get_count: Some(2),
            }
        );
        assert!(bad("trade clay copper").contains("usage"));
        assert!(bad("trade silk for clay").contains("not a resource"));
        assert!(bad("trade 0 clay for grain").contains("not a count"));
        assert!(bad("trade 2 2 clay for grain").contains("usage"));
        assert!(bad("trade clay for").contains("usage"));
    }

    #[test]
    fn offers() {
        assert_eq!(
            ok("offer Rook 1 clay 1 salt for 2 grain"),
            Command::Offer {
                to: Some("rook".to_string()),
                give: Bundle::from_pairs(&[(Resource::Clay, 1), (Resource::Salt, 1)]),
                get: Bundle::of(Resource::Grain, 2),
            }
        );
        // A leading number is a count, never a seat: no recipient is named.
        assert_eq!(
            ok("offer 3 clay for 1 grain"),
            Command::Offer {
                to: None,
                give: Bundle::of(Resource::Clay, 3),
                get: Bundle::of(Resource::Grain, 1),
            }
        );
        assert!(bad("offer").contains("usage"));
        assert!(bad("offer rook 1 clay").contains("missing \"for\""));
        assert!(bad("offer rook for 2 grain").contains("what you give"));
        assert!(bad("offer rook 1 clay for").contains("what you ask for"));
    }

    #[test]
    fn bundles() {
        assert_eq!(
            bundle(&["2", "clay,", "1", "salt"]).unwrap(),
            Bundle::from_pairs(&[(Resource::Clay, 2), (Resource::Salt, 1)])
        );
        assert_eq!(
            bundle(&["clay", "and", "clay"]).unwrap(),
            Bundle::of(Resource::Clay, 2)
        );
        assert!(bundle(&[]).is_err());
        assert!(bundle(&["2"]).unwrap_err().0.contains("of what"));
        assert!(bundle(&["2", "3", "clay"]).is_err());
        assert!(bundle(&["0", "clay"]).is_err());
        assert!(bundle(&["2", "silk"]).is_err());
    }

    #[test]
    fn discards() {
        assert_eq!(
            ok("discard 2 clay 1 salt"),
            Command::Discard(Bundle::from_pairs(&[
                (Resource::Clay, 2),
                (Resource::Salt, 1)
            ]))
        );
        assert!(parse("discard").is_err());
    }

    #[test]
    fn storm() {
        assert_eq!(
            ok("storm 4"),
            Command::Storm {
                tile: TileId(4),
                victim: None
            }
        );
        assert_eq!(
            ok("storm 4 Rook"),
            Command::Storm {
                tile: TileId(4),
                victim: Some("rook".to_string())
            }
        );
        assert_eq!(
            ok("move storm 4 wren"),
            Command::Storm {
                tile: TileId(4),
                victim: Some("wren".to_string())
            }
        );
        assert!(bad("storm 4 1").contains("not a number"));
        assert!(bad("storm").contains("which hex"));
        assert!(bad("storm here").contains("not a hex number"));
        assert!(parse("storm 4 a b").is_err());
    }

    #[test]
    fn queries() {
        assert_eq!(ok("query building"), Command::Query("BUILDING".to_string()));
        assert!(bad("query").contains("usage"));
        assert!(bad("query a b").contains("usage"));
    }

    #[test]
    fn unknown_commands_point_to_help() {
        assert!(bad("dance").contains("help"));
        assert!(bad("log x").contains("usage"));
        assert!(bad("log 0").contains("usage"));
        assert!(bad("log 1 2").contains("usage"));
        assert!(bad("hand please").contains("unexpected"));
        assert!(bad("board everything").contains("usage"));
    }

    #[test]
    fn help_mentions_every_command() {
        for word in [
            "board", "hand", "scores", "moves", "roll", "build", "upgrade", "buy", "play", "trade",
            "offer", "discard", "storm", "end", "log", "relvars", "query", "quit",
        ] {
            assert!(HELP.contains(word), "{word}");
        }
    }
}
