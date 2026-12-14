//! The game loop: reads commands, plays bots, prints what happens.
//!
//! [`Session`] is generic over the storage engine (in memory or Relvar's
//! persistent engine) and over its input and output, so tests can script a
//! whole game. It keeps no game state of its own between moves: every
//! answer is read from the relvars when it is needed.

use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::thread;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use isles::schema::names as n;
use isles::{
    Action, BuildingKind, Event, Game, GameError, Phase, PlayerId, Resource, SeatKind, TileId, bot,
    cost,
};
use relvar::{Relation, StorageEngine};

use crate::command::{self, BoardMode, Command};
use crate::render::{self, BoardIds, BoardView, Cast, HandView, Standing, Style, sgr};

/// How a session is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Colours on or off.
    pub style: Style,
    /// Pause after each bot move.
    pub bot_delay: Duration,
    /// Stop after this many turns (for bots-only games).
    pub max_turns: Option<u32>,
    /// Where the game is saved, for the goodbye message.
    pub saved_in: Option<String>,
    /// Print each input line after the prompt (when input is not a terminal,
    /// so a transcript reads like a session).
    pub echo: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            style: Style::PLAIN,
            bot_delay: Duration::ZERO,
            max_turns: None,
            saved_in: None,
            echo: false,
        }
    }
}

/// How a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Someone won.
    Won(PlayerId),
    /// A player typed `quit`.
    Quit,
    /// The input ended.
    InputClosed,
    /// The turn limit was reached without a winner.
    TurnLimit,
}

/// A bot that keeps acting within one turn this long is made to end it
/// (a guard against a policy that never ends its turn).
pub const BOT_ACTIONS_PER_TURN: usize = 120;

/// How many moves `moves` lists before summarising the rest.
const MOVES_SHOWN: usize = 40;

/// A game being played at a terminal.
pub struct Session<E: StorageEngine, R: BufRead, W: Write> {
    game: Game<E>,
    input: R,
    out: W,
    opts: Options,
    cast: Cast,
    /// The human who last had the prompt (hotseat hand-over).
    last_human: Option<PlayerId>,
    /// The last decision point announced: player, turn and phase.
    announced: Option<(PlayerId, u32, Phase)>,
    /// Bot moves in the current turn, and that turn.
    bot_streak: (u32, usize),
}

impl<E: StorageEngine, R: BufRead, W: Write> Session<E, R, W> {
    /// A session over `game`.
    ///
    /// # Errors
    ///
    /// A database error reading the players.
    pub fn new(game: Game<E>, input: R, out: W, opts: Options) -> Result<Self> {
        let cast = Cast::new(&game.players()?);
        Ok(Self {
            game,
            input,
            out,
            opts,
            cast,
            last_human: None,
            announced: None,
            bot_streak: (0, 0),
        })
    }

    /// The game, read-only.
    #[must_use]
    pub const fn game(&self) -> &Game<E> {
        &self.game
    }

    /// Gives back the game (closing the session).
    #[must_use]
    pub fn into_game(self) -> Game<E> {
        self.game
    }

    /// Gives back the game and the output written so far.
    #[must_use]
    pub fn into_parts(self) -> (Game<E>, W) {
        (self.game, self.out)
    }

    const fn style(&self) -> Style {
        self.opts.style
    }

    fn say(&mut self, text: &str) -> Result<()> {
        if text.ends_with('\n') {
            write!(self.out, "{text}")?;
        } else {
            writeln!(self.out, "{text}")?;
        }
        Ok(())
    }

    fn warn(&mut self, text: &str) -> Result<()> {
        let line = self.style().paint(&format!("✗ {text}"), sgr::ERROR);
        self.say(&line)
    }

    fn is_bot(&self, p: PlayerId) -> bool {
        self.cast
            .players()
            .any(|i| i.id == p && i.kind == SeatKind::Bot)
    }

    /// Prints the players, the seed and the island.
    ///
    /// # Errors
    ///
    /// A database or output error.
    pub fn intro(&mut self) -> Result<()> {
        let state = self.game.turn_state()?;
        let style = self.style();
        let title = style.paint("TUPLE ISLES", sgr::HEAD);
        let seats: Vec<String> = self
            .cast
            .players()
            .map(|p| format!("{} ({})", self.cast.painted(p.id, style), p.kind.name()))
            .collect();
        self.say(&format!(
            "{title}  ·  seed {}  ·  {}",
            state.seed,
            seats.join(", ")
        ))?;
        self.say(
            "Build outposts and causeways, collect resources when your hexes' numbers \
             are rolled, and be first to 10 victory points.",
        )?;
        if let Some(dir) = self.opts.saved_in.clone() {
            self.say(&format!(
                "Every move is saved in {dir} (resume with: tuple-isles load {dir})."
            ))?;
        }
        if self.cast.humans() > 0 {
            self.say("Type 'help' for commands, 'moves' for a numbered list of legal moves.")?;
        }
        Ok(())
    }

    /// Plays until someone wins, a player quits, the input ends or the turn
    /// limit is reached.
    ///
    /// # Errors
    ///
    /// Output errors and engine faults (a rule violation by a human is
    /// reported and the prompt returns; it never ends the session).
    pub fn run(&mut self) -> Result<Outcome> {
        loop {
            let state = self.game.turn_state()?;
            if state.phase == Phase::Over {
                let winner = self
                    .game
                    .winner()?
                    .context("the game is over but WINNER is empty")?;
                self.finale(Some(winner))?;
                return Ok(Outcome::Won(winner));
            }
            if self.opts.max_turns.is_some_and(|m| state.turn > m) {
                self.say(&format!(
                    "No winner after {} turns; stopping here.",
                    state.turn - 1
                ))?;
                self.finale(None)?;
                return Ok(Outcome::TurnLimit);
            }
            let awaiting = self.game.awaiting()?;
            if let Some(&b) = awaiting.iter().find(|p| self.is_bot(**p)) {
                self.bot_move(b, state.turn)?;
                continue;
            }
            let Some(&p) = awaiting.first() else {
                bail!("nobody can move in phase {}", state.phase);
            };
            if let Some(outcome) = self.human_step(p)? {
                return Ok(outcome);
            }
        }
    }

    fn bot_move(&mut self, b: PlayerId, turn: u32) -> Result<()> {
        if self.bot_streak.0 != turn {
            self.bot_streak = (turn, 0);
        }
        self.bot_streak.1 += 1;
        let action = if self.bot_streak.1 > BOT_ACTIONS_PER_TURN
            && self.game.legal_actions(b)?.contains(&Action::EndTurn)
        {
            Action::EndTurn
        } else {
            bot::choose(&self.game, b)?
        };
        let events = self
            .game
            .apply(b, &action)
            .with_context(|| format!("bot {} chose {action:?}", self.cast.name(b)))?;
        self.show_events(&events, b)?;
        if !self.opts.bot_delay.is_zero() {
            self.out.flush()?;
            thread::sleep(self.opts.bot_delay);
        }
        Ok(())
    }

    /// Humans whose private information may be printed now.
    fn private_viewers(&self, actor: PlayerId) -> Vec<PlayerId> {
        let humans: Vec<PlayerId> = self
            .cast
            .players()
            .filter(|p| p.kind == SeatKind::Human)
            .map(|p| p.id)
            .collect();
        if humans.len() == 1 {
            humans
        } else if humans.contains(&actor) {
            vec![actor]
        } else {
            Vec::new()
        }
    }

    fn show_events(&mut self, events: &[Event], actor: PlayerId) -> Result<()> {
        let style = self.style();
        let viewers = self.private_viewers(actor);
        for e in events {
            if matches!(e, Event::TurnBegan { .. }) {
                self.say("")?;
            }
            let mut line = render::event_line(&e.to_string(), &self.cast, style);
            match e {
                Event::CharterBought { player, kind } if viewers.contains(player) => {
                    let _ = write!(line, " (it is a {kind})");
                }
                Event::Raided {
                    thief,
                    victim,
                    resource,
                } if viewers.contains(thief) || viewers.contains(victim) => {
                    let _ = write!(line, " (1 {resource})");
                }
                Event::Won(_) => line = style.paint(&render::strip_ansi(&line), sgr::BOLD),
                _ => {}
            }
            self.say(&line)?;
        }
        Ok(())
    }

    /// Prints the winner, the final scores (everything revealed) and the board.
    fn finale(&mut self, winner: Option<PlayerId>) -> Result<()> {
        let style = self.style();
        if let Some(w) = winner {
            let points = self
                .game
                .scores()?
                .iter()
                .find(|s| s.player == w)
                .map_or(0, isles::Score::total_points);
            let banner = format!(
                "*** {} wins with {points} victory points! ***",
                self.cast.name(w)
            );
            let line = style.paint(&banner, self.cast.color(w));
            self.say(&line)?;
        }
        let board = self.board_text(None, BoardMode::Plain)?;
        self.say(&board)?;
        self.say("Final scores (monuments revealed):")?;
        let table = self.scores_text(None, true)?;
        self.say(&table)
    }

    fn announce(&mut self, p: PlayerId) -> Result<()> {
        let state = self.game.turn_state()?;
        let key = (p, state.turn, state.phase);
        if self.announced == Some(key) {
            return Ok(());
        }
        let style = self.style();
        let handover = self.cast.humans() > 1 && self.last_human != Some(p);
        if handover {
            let banner = format!(
                "════ {}'s move — pass the keyboard; others look away ════",
                self.cast.name(p)
            );
            let line = style.paint(&banner, self.cast.color(p));
            self.say(&line)?;
        }
        self.last_human = Some(p);
        let fresh_turn = self
            .announced
            .is_none_or(|(q, turn, _)| q != p || turn != state.turn);
        self.announced = Some(key);
        let show_board = matches!(
            state.phase,
            Phase::SetupOutpost | Phase::SetupCauseway | Phase::MoveStorm | Phase::FreeCauseways
        ) || (fresh_turn && state.phase == Phase::Roll);
        if show_board {
            let board = self.board_text(Some(p), BoardMode::Plain)?;
            self.say(&board)?;
        }
        if fresh_turn && !matches!(state.phase, Phase::SetupOutpost | Phase::SetupCauseway) {
            let hand = self.hand_text(p)?;
            self.say(&hand)?;
        }
        let hint = self.hint(p, state.phase)?;
        let line = format!("{}: {hint}", self.cast.painted(p, style));
        self.say(&line)
    }

    fn hint(&self, p: PlayerId, phase: Phase) -> Result<String> {
        Ok(match phase {
            Phase::SetupOutpost => "place a free outpost: build outpost <corner> \
                 (highlighted ids are free corners; 'moves' lists them)"
                .to_string(),
            Phase::SetupCauseway => {
                "place a free causeway touching it: build causeway <side>".to_string()
            }
            Phase::Roll => "roll (r), or play a charter first".to_string(),
            Phase::Discard => {
                let owed = self.game.discards_due()?.get(&p).copied().unwrap_or(0);
                format!(
                    "a 7 was rolled and you hold {} cards: discard {owed} (e.g. discard 2 clay 1 salt)",
                    self.game.hand(p)?.total()
                )
            }
            Phase::MoveStorm => "move the storm: storm <hex> [<player to raid>]".to_string(),
            Phase::Main => {
                "build, buy, play, trade or offer, then end (e). 'moves' lists options".to_string()
            }
            Phase::FreeCauseways => format!(
                "place {} free causeway(s): build causeway <side>",
                self.game.turn_state()?.free_causeways
            ),
            Phase::Over => "the game is over".to_string(),
        })
    }

    /// One prompt for human `p`. Returns an outcome when the session ends.
    fn human_step(&mut self, p: PlayerId) -> Result<Option<Outcome>> {
        self.announce(p)?;
        let state = self.game.turn_state()?;
        let style = self.style();
        let prompt = format!("[{} · {}]> ", self.cast.painted(p, style), state.phase);
        write!(self.out, "{prompt}")?;
        self.out.flush()?;
        let mut line = String::new();
        if self.input.read_line(&mut line)? == 0 {
            self.say("")?;
            self.goodbye()?;
            return Ok(Some(Outcome::InputClosed));
        }
        if self.opts.echo {
            self.say(line.trim_end())?;
        }
        match command::parse(&line) {
            Ok(Command::Quit) => {
                self.goodbye()?;
                Ok(Some(Outcome::Quit))
            }
            Ok(cmd) => {
                self.execute(p, cmd)?;
                Ok(None)
            }
            Err(e) => {
                self.warn(&e.to_string())?;
                Ok(None)
            }
        }
    }

    fn goodbye(&mut self) -> Result<()> {
        match self.opts.saved_in.clone() {
            Some(dir) => self.say(&format!(
                "Game saved in {dir}. Resume with: tuple-isles load {dir}"
            )),
            None => self.say("Goodbye! (This game was not saved; use --save DIR to keep one.)"),
        }
    }

    /// Plays `action` for `p`, printing the events or the refusal.
    fn act(&mut self, p: PlayerId, action: &Action) -> Result<bool> {
        match self.game.apply(p, action) {
            Ok(events) => {
                self.show_events(&events, p)?;
                Ok(true)
            }
            Err(e) => {
                self.refuse(&e)?;
                Ok(false)
            }
        }
    }

    fn refuse(&mut self, e: &GameError) -> Result<()> {
        let mut text = self.cast.name_players(&e.to_string(), Style::PLAIN);
        if matches!(e, GameError::WrongPhase { .. } | GameError::NotYourMove(_)) {
            text.push_str(" — type 'moves' to see what you can do");
        }
        self.warn(&text)
    }

    #[allow(clippy::too_many_lines)] // one arm per command
    fn execute(&mut self, p: PlayerId, cmd: Command) -> Result<()> {
        match cmd {
            Command::Nothing | Command::Quit => Ok(()),
            Command::Help => self.say(command::HELP),
            Command::Costs => {
                let text = render::costs(self.style());
                self.say(&text)
            }
            Command::Board(mode) => {
                let text = self.board_text(Some(p), mode)?;
                self.say(&text)
            }
            Command::Hand => {
                let text = self.hand_text(p)?;
                self.say(&text)
            }
            Command::Scores => {
                let reveal = self.cast.humans() == 0;
                let text = self.scores_text(Some(p), reveal)?;
                self.say(&text)
            }
            Command::Moves => self.list_moves(p),
            Command::Pick(k) => {
                let actions = self.game.legal_actions(p)?;
                match actions.get(k - 1) {
                    Some(a) => {
                        let a = a.clone();
                        let text = self.describe(p, &a)?;
                        let line = format!("→ {text}");
                        self.say(&line)?;
                        self.act(p, &a).map(drop)
                    }
                    None if actions.is_empty() => self.warn("you have no moves right now"),
                    None => self.warn(&format!(
                        "there are only {} moves; type 'moves' to list them",
                        actions.len()
                    )),
                }
            }
            Command::Roll => self.act(p, &Action::Roll).map(drop),
            Command::BuildOutpost(v) => self.act(p, &Action::BuildOutpost(v)).map(drop),
            Command::BuildCauseway(e) => self.act(p, &Action::BuildCauseway(e)).map(drop),
            Command::Upgrade(v) => self.act(p, &Action::BuildCitadel(v)).map(drop),
            Command::Buy => self.act(p, &Action::BuyCharter).map(drop),
            Command::PlayWarden => self.act(p, &Action::PlayWarden).map(drop),
            Command::PlaySurveyor => self.act(p, &Action::PlaySurveyor).map(drop),
            Command::PlayBounty(a, b) => self.act(p, &Action::PlayBounty(a, b)).map(drop),
            Command::PlayDecree(r) => self.act(p, &Action::PlayDecree(r)).map(drop),
            Command::Trade { give, get } => {
                if give == get {
                    return self.warn("trade one resource for a different one");
                }
                self.act(p, &Action::BankTrade { give, get }).map(drop)
            }
            Command::Offer { to, give, get } => self.offer(p, &to, give, get),
            Command::Discard(b) => self.act(p, &Action::Discard(b)).map(drop),
            Command::Storm { tile, victim } => self.storm(p, tile, victim.as_deref()),
            Command::End => self.act(p, &Action::EndTurn).map(drop),
            Command::Log(k) => {
                let lines = self.game.log(k)?;
                if lines.is_empty() {
                    return self.say("(the log is empty)");
                }
                for l in lines {
                    let line = render::event_line(&l, &self.cast, self.style());
                    self.say(&line)?;
                }
                Ok(())
            }
            Command::Relvars => self.relvars(),
            Command::Query(name) => self.query(p, &name),
        }
    }

    fn describe(&self, p: PlayerId, a: &Action) -> Result<String> {
        let style = self.style();
        let phase = self.game.turn_state()?.phase;
        let paid = phase == Phase::Main;
        let text = match a {
            Action::BankTrade { give, get } => {
                let rate = self.game.trade_rate(p, *give)?;
                format!("trade {rate} {give} for 1 {get} with the bank")
            }
            Action::BuildCauseway(_) if paid => {
                format!("{a} ({})", render::bundle(&cost::CAUSEWAY, style))
            }
            Action::BuildOutpost(_) if paid => {
                format!("{a} ({})", render::bundle(&cost::OUTPOST, style))
            }
            Action::BuildCitadel(_) => format!("{a} ({})", render::bundle(&cost::CITADEL, style)),
            Action::BuyCharter => format!("{a} ({})", render::bundle(&cost::CHARTER, style)),
            Action::Discard(b) => format!("discard {}", render::bundle(b, style)),
            Action::MoveStorm { tile, victim } => {
                let terrain = BoardView::read(&self.game)?
                    .hexes
                    .iter()
                    .find(|h| h.id == *tile)
                    .map_or("", |h| render::terrain_label(h.terrain));
                let raid = victim.map_or_else(String::new, |v| {
                    format!(" and raid {}", self.cast.painted(v, style))
                });
                format!("move the storm to hex {tile} ({terrain}){raid}")
            }
            other => other.to_string(),
        };
        Ok(self.cast.name_players(&text, style))
    }

    fn list_moves(&mut self, p: PlayerId) -> Result<()> {
        let actions = self.game.legal_actions(p)?;
        if actions.is_empty() {
            return self.say("You have no moves right now.");
        }
        let mut lines = Vec::new();
        for (i, a) in actions.iter().enumerate().take(MOVES_SHOWN) {
            lines.push(format!("{:>4}. {}", i + 1, self.describe(p, a)?));
        }
        if actions.len() > MOVES_SHOWN {
            lines.push(format!(
                "      … and {} more (type the number, or the command itself)",
                actions.len() - MOVES_SHOWN
            ));
        }
        if self.game.turn_state()?.phase == Phase::Main && self.cast.players().count() > 1 {
            lines.push(
                "      also: offer <player> <bundle> for <bundle> to trade with a player"
                    .to_string(),
            );
        }
        self.say(&lines.join("\n"))
    }

    fn offer(
        &mut self,
        p: PlayerId,
        to: &str,
        give: isles::Bundle,
        get: isles::Bundle,
    ) -> Result<()> {
        let style = self.style();
        let Some(with) = self.cast.find(to) else {
            return self.warn(&format!("there is no player {to:?}"));
        };
        if with == p {
            return self.warn("you cannot trade with yourself");
        }
        let state = self.game.turn_state()?;
        if state.phase != Phase::Main || state.current != p {
            return self.warn("you can offer trades on your own turn, after rolling");
        }
        let hand = self.game.hand(p)?;
        if !hand.covers(&give) {
            return self.warn(&format!(
                "you cannot give {}: you hold {}",
                render::bundle(&give, style),
                render::bundle(&hand, style)
            ));
        }
        let accepted = if self.is_bot(with) {
            bot::accepts_trade(&self.game, with, p, &give, &get)?
        } else {
            let question = format!(
                "{}: {} offers you {} for your {}. Accept? (y/n) ",
                self.cast.painted(with, style),
                self.cast.painted(p, style),
                render::bundle(&give, style),
                render::bundle(&get, style)
            );
            write!(self.out, "{question}")?;
            self.out.flush()?;
            let mut answer = String::new();
            self.input.read_line(&mut answer)?;
            if self.opts.echo {
                self.say(answer.trim_end())?;
            }
            matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes")
        };
        if !accepted {
            let line = format!("{} declines.", self.cast.painted(with, style));
            return self.say(&line);
        }
        let line = format!("{} accepts.", self.cast.painted(with, style));
        self.say(&line)?;
        self.act(p, &Action::PlayerTrade { with, give, get })
            .map(drop)
    }

    fn storm(&mut self, p: PlayerId, tile: TileId, victim: Option<&str>) -> Result<()> {
        let style = self.style();
        if let Some(name) = victim {
            let Some(v) = self.cast.find(name) else {
                return self.warn(&format!("there is no player {name:?}"));
            };
            return self
                .act(
                    p,
                    &Action::MoveStorm {
                        tile,
                        victim: Some(v),
                    },
                )
                .map(drop);
        }
        let targets: Vec<PlayerId> = self
            .game
            .legal_actions(p)?
            .into_iter()
            .filter_map(|a| match a {
                Action::MoveStorm {
                    tile: t,
                    victim: Some(v),
                } if t == tile => Some(v),
                _ => None,
            })
            .collect();
        match targets.as_slice() {
            [] => self
                .act(p, &Action::MoveStorm { tile, victim: None })
                .map(drop),
            [only] => {
                let line = format!(
                    "(raiding {}, the only player there with cards)",
                    self.cast.painted(*only, style)
                );
                self.say(&line)?;
                self.act(
                    p,
                    &Action::MoveStorm {
                        tile,
                        victim: Some(*only),
                    },
                )
                .map(drop)
            }
            several => {
                let names: Vec<String> = several
                    .iter()
                    .map(|v| format!("storm {tile} {}", self.cast.name(*v)))
                    .collect();
                self.warn(&format!("whom do you raid? {}", names.join(" | ")))
            }
        }
    }

    fn relvars(&mut self) -> Result<()> {
        let db = self.game.database();
        let mut names = db.list_relvars();
        names.sort();
        let mut lines = vec![format!(
            "The game is {} relvars in a Relvar database:",
            names.len()
        )];
        let mut row = String::new();
        for (i, name) in names.iter().enumerate() {
            let card = db.query(name)?.cardinality();
            let _ = write!(row, "  {name:<15}{card:>4}");
            if i % 4 == 3 {
                lines.push(std::mem::take(&mut row));
            }
        }
        if !row.is_empty() {
            lines.push(row);
        }
        lines.push("Type 'query <RELVAR>' to see one.".to_string());
        self.say(&lines.join("\n"))
    }

    /// The relvar as `viewer` may see it: other players' hands and charters,
    /// and the random generator's state, are hidden — with relational
    /// algebra, of course.
    fn visible(&self, name: &str, rel: Relation, viewer: PlayerId) -> Result<(Relation, bool)> {
        let mine = move |t: &relvar::Tuple| t.get_typed::<i64>("player_id") == Some(viewer.0);
        Ok(match name {
            n::HAND | n::HELD => (rel.restrict(mine), true),
            n::CHARTER => {
                let db = self.game.database();
                let known = db
                    .query(n::HELD)?
                    .restrict(mine)
                    .project(&["card_id"])
                    .map_err(|e| anyhow::anyhow!("{e}"))?
                    .union(
                        &db.query(n::PLAYED)?
                            .project(&["card_id"])
                            .map_err(|e| anyhow::anyhow!("{e}"))?,
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                (rel.semijoin(&known), true)
            }
            n::GAME => {
                let attrs: Vec<String> = rel
                    .relation_type()
                    .heading()
                    .attribute_names()
                    .filter(|a| a.as_str() != "rng")
                    .cloned()
                    .collect();
                let attrs: Vec<&str> = attrs.iter().map(String::as_str).collect();
                (
                    rel.project(&attrs).map_err(|e| anyhow::anyhow!("{e}"))?,
                    true,
                )
            }
            _ => (rel, false),
        })
    }

    fn query(&mut self, p: PlayerId, name: &str) -> Result<()> {
        let db = self.game.database();
        let Some(actual) = db
            .list_relvars()
            .into_iter()
            .find(|r| r.eq_ignore_ascii_case(name))
        else {
            return self.warn(&format!(
                "no relvar called {name}; type 'relvars' for the list"
            ));
        };
        let rel = db.query(&actual)?;
        let (rel, filtered) = self.visible(&actual, rel, p)?;
        let mut text = render::relation_table(&actual, &rel, 500, self.style());
        if filtered {
            text.push_str("(tuples and attributes hidden from you are filtered out)\n");
        }
        self.say(&text)
    }

    fn board_text(&self, viewer: Option<PlayerId>, mode: BoardMode) -> Result<String> {
        let view = BoardView::read(&self.game)?;
        let mut ids = BoardIds {
            all_corners: mode == BoardMode::Corners,
            all_sides: mode == BoardMode::Sides,
            ..BoardIds::default()
        };
        if let Some(p) = viewer {
            for a in self.game.legal_actions(p)? {
                match a {
                    Action::BuildOutpost(v) if mode != BoardMode::Sides => {
                        ids.corners.insert(v);
                    }
                    Action::BuildCauseway(e) if mode != BoardMode::Corners => {
                        ids.sides.insert(e);
                    }
                    _ => {}
                }
            }
        }
        Ok(render::board(&view, &self.cast, &ids, self.style()))
    }

    fn hand_text(&self, p: PlayerId) -> Result<String> {
        let state = self.game.turn_state()?;
        let score = self
            .game
            .scores()?
            .into_iter()
            .find(|s| s.player == p)
            .context("no score for the player")?;
        let mut rates = [4; 5];
        for r in Resource::ALL {
            rates[r.index()] = self.game.trade_rate(p, r)?;
        }
        let mut buildings: Vec<(isles::VertexId, BuildingKind)> = Vec::new();
        for kind in [BuildingKind::Outpost, BuildingKind::Citadel] {
            buildings.extend(
                self.game
                    .buildings_of(p, kind)?
                    .into_iter()
                    .map(|v| (v, kind)),
            );
        }
        let mut charters: Vec<(isles::CharterKind, bool)> = self
            .game
            .charters_held(p)?
            .into_iter()
            .map(|(_, kind, bought)| (kind, bought == state.turn))
            .collect();
        charters.sort();
        let view = HandView {
            player: p,
            cards: self.game.hand(p)?,
            charters,
            pieces_left: (
                cost::OUTPOSTS_PER_PLAYER.saturating_sub(score.outposts),
                cost::CITADELS_PER_PLAYER.saturating_sub(score.citadels),
                cost::CAUSEWAYS_PER_PLAYER.saturating_sub(score.causeways),
            ),
            rates,
            buildings,
        };
        Ok(render::hand(&view, &self.cast, self.style()))
    }

    fn scores_text(&self, viewer: Option<PlayerId>, reveal: bool) -> Result<String> {
        let state = self.game.turn_state()?;
        let standing = Standing {
            scores: self.game.scores()?,
            awards: self.game.awards()?,
            deck: self.game.deck_size()?,
            bank: self.game.bank()?,
            dice: self.game.dice()?,
            turn: state.turn,
            phase: state.phase.to_string(),
            current: state.current,
        };
        Ok(render::scores(
            &standing,
            &self.cast,
            viewer,
            reveal,
            self.style(),
        ))
    }
}
