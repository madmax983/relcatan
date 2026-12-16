//! The game loop: reads commands, plays bots, prints what happens.
//!
//! [`Session`] is generic over the storage engine (in memory or Relvar's
//! persistent engine) and over its input and output, so tests can script a
//! whole game. It keeps no game state of its own between moves: every
//! answer is read from the relvars when it is needed.
//!
//! Trades between players are offers stored in the game: `offer` makes one
//! ([`Action::OfferTrade`]), and while it is pending the game awaits only
//! the player it was made to. A bot answers with [`bot::choose`]; a human
//! is handed the keyboard (on a hotseat) and asked `Accept? (y/n)`.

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

use crate::command::{self, BoardMode, Command, MOVES_SHOWN};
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

    /// Reads one line of input, or `None` at the end of the input. Bytes
    /// that are not UTF-8 are replaced (U+FFFD), never fatal.
    fn read_line(&mut self) -> Result<Option<String>> {
        let mut bytes = Vec::new();
        if self.input.read_until(b'\n', &mut bytes)? == 0 {
            return Ok(None);
        }
        let line = String::from_utf8_lossy(&bytes).into_owned();
        if self.opts.echo {
            self.say(line.trim_end())?;
        }
        Ok(Some(line))
    }

    fn is_bot(&self, p: PlayerId) -> bool {
        self.cast
            .players()
            .any(|i| i.id == p && i.kind == SeatKind::Bot)
    }

    /// Prints the players and how to play. The seed is printed only when
    /// bots play every seat: it reproduces the charter deck and every roll,
    /// so a human player sees it when the game ends.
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
        let seed = if self.cast.humans() == 0 {
            format!("  ·  seed {}", state.seed)
        } else {
            String::new()
        };
        self.say(&format!("{title}{seed}  ·  {}", seats.join(", ")))?;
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
        self.say(&table)?;
        let seed = self.game.turn_state()?.seed;
        self.say(&format!(
            "This game's seed was {seed} (it chose the island, the charter deck and every roll)."
        ))
    }

    /// On a hotseat hand-over to `p`, a banner and a wait for Enter before
    /// anything private is printed. Returns `false` if the input ended while
    /// waiting.
    fn hand_over(&mut self, p: PlayerId) -> Result<bool> {
        let handover = self.cast.humans() > 1 && self.last_human != Some(p);
        if handover {
            let name = self.cast.name(p);
            let banner = format!("════ {name}'s move — pass the keyboard; others look away ════");
            let line = self.style().paint(&banner, self.cast.color(p));
            self.say(&line)?;
            write!(self.out, "(press Enter when {name} is at the keyboard) ")?;
            self.out.flush()?;
            if self.read_line()?.is_none() {
                return Ok(false);
            }
        }
        self.last_human = Some(p);
        Ok(true)
    }

    /// Introduces `p`'s decision: the hand-over (see [`Self::hand_over`]),
    /// then the board, the hand and a hint as needed. Returns `false` if the
    /// input ended while waiting.
    fn announce(&mut self, p: PlayerId) -> Result<bool> {
        let state = self.game.turn_state()?;
        let key = (p, state.turn, state.phase);
        if self.announced == Some(key) {
            return Ok(true);
        }
        let style = self.style();
        if !self.hand_over(p)? {
            return Ok(false);
        }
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
        let hint = self.hint(p, &state)?;
        let line = format!("{}: {hint}", self.cast.painted(p, style));
        self.say(&line)?;
        Ok(true)
    }

    fn hint(&self, p: PlayerId, state: &isles::TurnState) -> Result<String> {
        Ok(match state.phase {
            Phase::SetupOutpost => "place a free outpost: build outpost <corner> \
                 (highlighted ids are free corners; 'moves' lists them)"
                .to_string(),
            Phase::SetupCauseway => {
                "place a free causeway touching it: build causeway <side>".to_string()
            }
            Phase::Roll if state.charter_played => "roll (r)".to_string(),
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
                state.free_causeways
            ),
            Phase::Offer => "answer the trade offer: accept (y) or decline (n)".to_string(),
            Phase::Over => "the game is over".to_string(),
        })
    }

    /// One prompt for human `p`. Returns an outcome when the session ends.
    fn human_step(&mut self, p: PlayerId) -> Result<Option<Outcome>> {
        if self.game.turn_state()?.phase == Phase::Offer {
            return self.answer_offer(p);
        }
        if !self.announce(p)? {
            return self.input_closed().map(Some);
        }
        let state = self.game.turn_state()?;
        let style = self.style();
        let prompt = format!("[{} · {}]> ", self.cast.painted(p, style), state.phase);
        write!(self.out, "{prompt}")?;
        self.out.flush()?;
        let Some(line) = self.read_line()? else {
            return self.input_closed().map(Some);
        };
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

    fn input_closed(&mut self) -> Result<Outcome> {
        self.say("")?;
        self.goodbye()?;
        Ok(Outcome::InputClosed)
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
            Command::Moves { all } => self.list_moves(p, all),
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
            Command::Trade {
                give,
                get,
                give_count,
                get_count,
            } => self.bank_trade(p, give, get, give_count, get_count),
            Command::Offer { to, give, get } => self.offer(p, to.as_deref(), give, get),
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

    fn list_moves(&mut self, p: PlayerId, all: bool) -> Result<()> {
        let actions = self.game.legal_actions(p)?;
        if actions.is_empty() {
            return self.say("You have no moves right now.");
        }
        let shown = if all { actions.len() } else { MOVES_SHOWN };
        let mut lines = Vec::new();
        for (i, a) in actions.iter().enumerate().take(shown) {
            lines.push(format!("{:>4}. {}", i + 1, self.describe(p, a)?));
        }
        if actions.len() > shown {
            lines.push(format!(
                "      … and {} more: type 'moves all' to list every one",
                actions.len() - shown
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

    /// Trades with the bank `give` for `get`, as many times as the counts
    /// say (each count may be left out; the counts must match the
    /// player's rate).
    fn bank_trade(
        &mut self,
        p: PlayerId,
        give: Resource,
        get: Resource,
        give_count: Option<u32>,
        get_count: Option<u32>,
    ) -> Result<()> {
        if give == get {
            return self.warn("trade one resource for a different one");
        }
        let rate = self.game.trade_rate(p, give)?;
        let times = match (give_count, get_count) {
            (None, None) => Some(1),
            (None, Some(m)) => Some(m),
            (Some(n), None) => (n % rate == 0).then_some(n / rate),
            (Some(n), Some(m)) => (n == rate * m).then_some(m),
        };
        let Some(times) = times.filter(|t| *t > 0) else {
            return self.warn(&format!(
                "your bank rate for {give} is {rate}:1: trade {rate} {give} for 1 {get}, \
                 or {} {give} for 2 {get}",
                2 * rate
            ));
        };
        let action = Action::BankTrade { give, get };
        let state = self.game.turn_state()?;
        if times > 1 && state.phase == Phase::Main && state.current == p {
            let held = self.game.hand(p)?[give];
            if held < rate * times {
                return self.warn(&format!(
                    "{times} trades at {rate}:1 need {} {give}; you hold {held}",
                    rate * times
                ));
            }
            let banked = self.game.bank()?[get];
            if banked < times {
                return self.warn(&format!("the bank has only {banked} {get}"));
            }
        }
        for _ in 0..times {
            if !self.act(p, &action)? {
                break;
            }
        }
        Ok(())
    }

    /// Whom an offer goes to: the named player, or the only other player
    /// when no name was given.
    fn recipient(&mut self, p: PlayerId, to: Option<&str>) -> Result<Option<PlayerId>> {
        if let Some(name) = to {
            let found = self.cast.find(name);
            if found.is_none() {
                self.warn(&format!(
                    "there is no player {name:?}; name one of: {}",
                    self.other_names(p)
                ))?;
            }
            return Ok(found);
        }
        let others: Vec<PlayerId> = self
            .cast
            .players()
            .map(|i| i.id)
            .filter(|q| *q != p)
            .collect();
        if let [only] = others.as_slice() {
            return Ok(Some(*only));
        }
        self.warn(&format!(
            "offer to whom? name the player first, e.g. offer {} 3 clay for 1 grain \
             (players: {})",
            self.cast.name(others.first().copied().unwrap_or(p)),
            self.other_names(p)
        ))?;
        Ok(None)
    }

    fn other_names(&self, p: PlayerId) -> String {
        self.cast
            .players()
            .filter(|i| i.id != p)
            .map(|i| i.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Human `p` answers the pending offer: after the hand-over, their hand
    /// and the terms, then `Accept? (y/n)`. A responder who cannot pay is
    /// told so (only them: the offer itself never says) and may only
    /// decline. Returns an outcome when the session ends.
    fn answer_offer(&mut self, p: PlayerId) -> Result<Option<Outcome>> {
        let offer = self
            .game
            .offer()?
            .context("the game awaits an answer but no offer is pending")?;
        if !self.hand_over(p)? {
            return self.input_closed().map(Some);
        }
        let state = self.game.turn_state()?;
        // Whoever moves next is announced afresh (a hotseat hand-over back
        // to the proposer included).
        self.announced = Some((p, state.turn, Phase::Offer));
        let style = self.style();
        let hand = self.hand_text(p)?;
        self.say(&hand)?;
        let terms = format!(
            "{}: {} offers you {} for your {}.",
            self.cast.painted(p, style),
            self.cast.painted(offer.proposer, style),
            render::bundle(&offer.give, style),
            render::bundle(&offer.get, style)
        );
        if !self.game.legal_actions(p)?.contains(&Action::AcceptTrade) {
            self.say(&format!(
                "{terms} You cannot pay that, so you can only decline."
            ))?;
            write!(self.out, "(press Enter to decline) ")?;
            self.out.flush()?;
            let Some(line) = self.read_line()? else {
                return self.input_closed().map(Some);
            };
            if matches!(line.trim().to_ascii_lowercase().as_str(), "q" | "quit") {
                self.goodbye()?;
                return Ok(Some(Outcome::Quit));
            }
            self.act(p, &Action::DeclineTrade)?;
            return Ok(None);
        }
        loop {
            write!(self.out, "{terms} Accept? (y/n) ")?;
            self.out.flush()?;
            let Some(line) = self.read_line()? else {
                return self.input_closed().map(Some);
            };
            let answer = match line.trim().to_ascii_lowercase().as_str() {
                "y" | "yes" => Action::AcceptTrade,
                "n" | "no" => Action::DeclineTrade,
                "q" | "quit" => {
                    self.goodbye()?;
                    return Ok(Some(Outcome::Quit));
                }
                _ => {
                    self.warn("answer y to accept the trade or n to decline it")?;
                    continue;
                }
            };
            self.act(p, &answer)?;
            return Ok(None);
        }
    }

    /// Human `p` offers `give` for `get`; the game then awaits the other
    /// player's answer (see [`Self::answer_offer`]).
    fn offer(
        &mut self,
        p: PlayerId,
        to: Option<&str>,
        give: isles::Bundle,
        get: isles::Bundle,
    ) -> Result<()> {
        let style = self.style();
        let Some(with) = self.recipient(p, to)? else {
            return Ok(());
        };
        if with == p {
            return self.warn("you cannot trade with yourself");
        }
        let state = self.game.turn_state()?;
        if state.phase != Phase::Main || state.current != p {
            return self.warn("you can offer trades on your own turn, after rolling");
        }
        if Resource::ALL.iter().any(|&r| give[r] > 0 && get[r] > 0) {
            return self.warn("a resource cannot be on both sides of a trade");
        }
        let hand = self.game.hand(p)?;
        if !hand.covers(&give) {
            return self.warn(&format!(
                "you cannot give {}: you hold {}",
                render::bundle(&give, style),
                render::bundle(&hand, style)
            ));
        }
        // Whether `with` can pay is theirs to know: the offer is made
        // either way, and they answer it.
        self.act(p, &Action::OfferTrade { with, give, get })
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

    /// The relvar as `viewer` may see it, with a note on what was hidden —
    /// by relational algebra, of course. Hidden: other players' hands and
    /// charters, the kinds of charters nobody has shown, the deck (card ids
    /// and positions would give away its order and, with ids assigned by
    /// kind, what is in it), and the random generator and the seed (which
    /// reproduce the deck's shuffle and every roll).
    fn visible(
        &self,
        name: &str,
        rel: Relation,
        viewer: PlayerId,
    ) -> Result<(Relation, Option<String>)> {
        const FILTERED: &str = "(tuples and attributes hidden from you are filtered out)";
        fn algebra(e: impl std::fmt::Display) -> anyhow::Error {
            anyhow::anyhow!("{e}")
        }
        let mine = move |t: &relvar::Tuple| t.get_typed::<i64>("player_id") == Some(viewer.0);
        Ok(match name {
            n::HAND | n::HELD => (rel.restrict(mine), Some(FILTERED.to_string())),
            n::CHARTER => {
                let db = self.game.database();
                let known = db
                    .query(n::HELD)?
                    .restrict(mine)
                    .project(&["card_id"])
                    .map_err(algebra)?
                    .union(
                        &db.query(n::PLAYED)?
                            .project(&["card_id"])
                            .map_err(algebra)?,
                    )
                    .map_err(algebra)?;
                (rel.semijoin(&known), Some(FILTERED.to_string()))
            }
            n::DECK => {
                let left = rel.cardinality();
                (
                    rel.restrict(|_| false),
                    Some(format!(
                        "({left} charter{} left in the deck; which ones, and their order, are hidden)",
                        if left == 1 { " is" } else { "s are" }
                    )),
                )
            }
            n::GAME => {
                let attrs: Vec<String> = rel
                    .relation_type()
                    .heading()
                    .attribute_names()
                    .filter(|a| !matches!(a.as_str(), "rng" | "seed"))
                    .cloned()
                    .collect();
                let attrs: Vec<&str> = attrs.iter().map(String::as_str).collect();
                (
                    rel.project(&attrs).map_err(algebra)?,
                    Some("(the random generator and the seed are hidden)".to_string()),
                )
            }
            _ => (rel, None),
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
        let (rel, note) = self.visible(&actual, rel, p)?;
        let mut text = render::relation_table(&actual, &rel, 500, self.style());
        if let Some(note) = note {
            text.push_str(&note);
            text.push('\n');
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
            known: self.game.knowledge()?,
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
