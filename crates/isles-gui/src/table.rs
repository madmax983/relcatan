//! The game as the window plays it: whose move it is, who sits at the
//! keyboard, what a click or a button does, and what the panel shows.
//!
//! [`Table`] knows nothing about gpui, so every rule of the interface is
//! tested here without a window. Like the terminal game it keeps no game
//! state of its own: every answer is read from the relvars, and every move
//! goes through [`Game::apply`]. It holds only what belongs to the
//! interface: the log as it was told (with private notes for the players
//! allowed to read them), the latest trade news, the half-made choices in the
//! panel (a discard being picked, a bounty's resources, a trade offer being
//! built) and who is at the keyboard.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context as _, Result};
use isles::bot::TradeCounsel;
use isles::{
    Action, Award, Bundle, CharterKind, Event, Game, Knowledge, Offer, Phase, PlayerId, Resource,
    Score, SeatKind, TileId, TurnState, bot, cost,
};
use isles_cli::render::{BoardView, Cast, Style};
use isles_cli::session::BOT_ACTIONS_PER_TURN;
use relvar::StorageEngine;

use crate::assist::{self, Goal, Note, Partner};
use crate::geometry::{Clickable, Geometry, Spot};
use crate::moves::{BuildMode, Choice, Moves};
use crate::text;
use crate::trade::{Draft, Side, Trading};

/// How many log lines are kept for the panel.
pub const LOG_KEPT: usize = 200;

/// How a table is run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// The pause before each bot move, so people can follow it.
    pub bot_delay: Duration,
    /// Stop after this many turns (for bots-only games).
    pub max_turns: Option<u32>,
    /// Where the game is saved, if it is.
    pub saved_in: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bot_delay: Duration::from_millis(600),
            max_turns: None,
            saved_in: None,
        }
    }
}

/// Who moves next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mover {
    /// A bot, moved by the window on a timer.
    Bot(PlayerId),
    /// A human, at the keyboard.
    Human(PlayerId),
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Several humans share the keyboard: before anything private is shown,
    /// the named player must take it.
    Handover(PlayerId),
    /// The island and the panel.
    Board,
    /// The game is over: a winner, or none when the turn limit stopped it.
    Over(Option<PlayerId>),
}

/// What a log line is about, for how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// Anything else.
    Plain,
    /// A turn begins.
    Turn,
    /// A trade between players: an offer, its answer and the cards an
    /// accepted offer moved.
    Trade,
}

/// One line of the game log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// What everyone may read, with player names ("You" in the second person).
    pub text: String,
    /// The first player the line mentions (for its colour).
    pub player: Option<PlayerId>,
    /// What the line is about.
    pub kind: LineKind,
    /// A note only some players may read (a bought charter's kind, the card
    /// a raid took), and who they are.
    pub private: Option<(String, Vec<PlayerId>)>,
}

impl LogLine {
    /// The line as `viewer` may read it (`reveal` shows every note).
    #[must_use]
    pub fn shown_to(&self, viewer: Option<PlayerId>, reveal: bool) -> String {
        match &self.private {
            Some((note, readers)) if reveal || viewer.is_some_and(|v| readers.contains(&v)) => {
                format!("{}{note}", self.text)
            }
            _ => self.text.clone(),
        }
    }
}

/// What the latest trade news says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeNews {
    /// An offer was made and waits for its answer.
    Offered,
    /// The offer was accepted.
    Accepted,
    /// The offer was declined.
    Declined,
}

/// The latest trade between players this turn, shown over the board so
/// everyone can follow it (bots' trades included).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// The news, with player names: "Wren offers Heron 1 grain for 1
    /// copper", "Heron accepts Wren's offer of 1 grain for 1 copper".
    pub text: String,
    /// Offered, accepted or declined.
    pub news: TradeNews,
    /// Who made the news: the proposer of an offer, the responder of an
    /// answer.
    pub player: PlayerId,
}

/// A half-made choice in the panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picks {
    /// What clicks on the board build in the main phase.
    pub mode: Option<BuildMode>,
    /// The resources picked for a bounty.
    pub bounty: Vec<Resource>,
    /// Whether the bounty picker is open.
    pub bounty_open: bool,
    /// Whether the decree picker is open.
    pub decree_open: bool,
    /// The resource picked to give the bank.
    pub bank_give: Option<Resource>,
    /// The cards picked to discard.
    pub discard: Bundle,
    /// The hex the storm is going to, and whom it may raid there.
    pub raid: Option<(TileId, Vec<PlayerId>)>,
    /// The trade offer being built, while the offer picker is open.
    pub offer: Option<Draft>,
}

/// Something the player at the keyboard can press.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// Make this move (a button for a listed move).
    Play(Action),
    /// Choose (or, again, put away) what board clicks build.
    Build(BuildMode),
    /// Open or close the bounty picker.
    ToggleBounty,
    /// Pick a resource for the bounty.
    BountyPick(Resource),
    /// Open or close the decree picker.
    ToggleDecree,
    /// Pick (or, again, put back) the resource to give the bank.
    BankGive(Resource),
    /// Receive this resource from the bank for the picked one.
    BankGet(Resource),
    /// Add a card to the discard.
    DiscardPick(Resource),
    /// Take a card back out of the discard.
    DiscardUnpick(Resource),
    /// Pick the discard for the player: the cards they hold most of.
    DiscardAuto,
    /// Discard the picked cards.
    DiscardConfirm,
    /// Raid this player with the storm (after picking its hex).
    Raid(PlayerId),
    /// Open (or, again, put away) the picker for offering a player a trade.
    ToggleOffer,
    /// Offer the trade being built to this player.
    OfferTo(PlayerId),
    /// Put one more of a resource on a side of the offer being built.
    OfferMore(Side, Resource),
    /// Take one of a resource off a side of the offer being built.
    OfferLess(Side, Resource),
    /// Fill the offer being built (opening the picker) with the trade
    /// assistant's idea of this index.
    OfferIdea(usize),
    /// Send the offer being built.
    OfferSend,
    /// Put away every half-made choice.
    Cancel,
    /// The player named on the hand-over screen has the keyboard.
    TakeKeyboard,
}

/// One seat in the scores table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeatRow {
    /// The seat.
    pub player: PlayerId,
    /// The player's name.
    pub name: String,
    /// Human or bot.
    pub kind: SeatKind,
    /// Points, as the player at the keyboard may see them.
    pub points: String,
    /// Cards in hand.
    pub cards: u32,
    /// Charters held.
    pub charters: u32,
    /// Wardens played.
    pub wardens: u32,
    /// Longest causeway.
    pub longest: u32,
    /// Outposts and citadels standing.
    pub buildings: (u32, u32),
    /// Whether it is this seat's turn.
    pub current: bool,
}

/// The hand of the player at the keyboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hand {
    /// Whose.
    pub player: PlayerId,
    /// The cards.
    pub cards: Bundle,
    /// Charters held, and whether each was bought this turn.
    pub charters: Vec<(CharterKind, bool)>,
    /// Pieces left: outposts, citadels, causeways.
    pub pieces_left: (u32, u32, u32),
    /// The bank's rate for each resource (4, 3 or 2).
    pub rates: [u32; 5],
}

/// Everything the window draws, read from the relvars after each change.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    /// Which screen.
    pub screen: Screen,
    /// The island and its pieces.
    pub board: BoardView,
    /// Its shape.
    pub geometry: Geometry,
    /// Where the player at the keyboard may click.
    pub clickable: Clickable,
    /// The turn number.
    pub turn: u32,
    /// The phase.
    pub phase: Phase,
    /// Whose turn it is.
    pub current: PlayerId,
    /// The dice, if rolled this turn.
    pub dice: Option<(u32, u32)>,
    /// The scores table.
    pub seats: Vec<SeatRow>,
    /// Award holders.
    pub awards: Vec<(Award, Option<PlayerId>)>,
    /// The bank.
    pub bank: Bundle,
    /// Charters left in the deck.
    pub deck: usize,
    /// The hand shown, if any.
    pub hand: Option<Hand>,
    /// The player at the keyboard, if one may move now.
    pub actor: Option<PlayerId>,
    /// Their moves.
    pub moves: Moves,
    /// Their moves with no control of their own, described with player names.
    pub other: Vec<(String, Action)>,
    /// What they should do (or who is playing).
    pub hint: String,
    /// The log, newest last: each line, the player it is about and its kind.
    pub log: Vec<(String, Option<PlayerId>, LineKind)>,
    /// The trade offer waiting for an answer (its terms are public).
    pub offer: Option<Offer>,
    /// What the player at the keyboard may offer, when they may make
    /// offers (their own main phase), with the trade assistant's ideas.
    pub trading: Option<Trading>,
    /// What the offer being built would do, and whether its partner can
    /// pay, as far as the table knows (empty with no offer being built).
    pub offer_preview: Vec<Note>,
    /// The latest trade news this turn.
    pub toast: Option<Toast>,
    /// The seed, shown once nobody can gain from it.
    pub seed: Option<u64>,
    /// Once the game is over: who won, with how many points.
    pub banner: Option<String>,
    /// The last refusal or warning.
    pub status: Option<String>,
    /// Half-made choices.
    pub picks: Picks,
    /// Player names by seat.
    pub names: BTreeMap<PlayerId, String>,
    /// Where the game is saved.
    pub saved_in: Option<String>,
}

impl Snapshot {
    /// The name of seat `p`.
    #[must_use]
    pub fn name(&self, p: PlayerId) -> String {
        self.names
            .get(&p)
            .cloned()
            .unwrap_or_else(|| format!("player {p}"))
    }
}

/// The command a key stands for now, if any.
///
/// `r` rolls, `e` ends the turn, `b` buys a charter, `1`/`2`/`3` choose causeways, outposts or citadels
/// to build, `w`/`s` play a warden or a surveyor, `escape` puts away
/// half-made choices, and `space` (only: `enter` also sends moves, so a
/// double press could skip the screen) takes the keyboard on the hand-over
/// screen. While a discard is owed, `a` picks one and `enter`
/// makes it; while the storm waits for a victim, `1` to `4` pick one;
/// `t` opens the picker for offering a trade and `enter` sends the offer;
/// while the picker is open, `1` to the number of ideas shown (at most
/// [`assist::IDEAS_SHOWN`]) fill it with that trade idea and
/// `tab` with the next one (instead of choosing what to build);
/// `y` and `n` accept or decline a trade offered to the player.
/// Keys whose move is not legal now do nothing.
#[must_use]
pub fn shortcut(key: &str, s: &Snapshot) -> Option<Command> {
    if let Screen::Handover(_) = s.screen {
        return (key == "space").then_some(Command::TakeKeyboard);
    }
    s.actor?;
    let m = &s.moves;
    if let Some((_, victims)) = &s.picks.raid {
        if key == "escape" {
            return Some(Command::Cancel);
        }
        let n: usize = key.parse().ok()?;
        return victims.get(n.checked_sub(1)?).map(|v| Command::Raid(*v));
    }
    if !m.discards.is_empty() {
        return match key {
            "a" => Some(Command::DiscardAuto),
            "enter" => m
                .discards
                .contains(&s.picks.discard)
                .then_some(Command::DiscardConfirm),
            "escape" => Some(Command::Cancel),
            _ => None,
        };
    }
    if let (Some(draft), Some(t)) = (&s.picks.offer, &s.trading) {
        if key == "tab" {
            let next = t.idea_of(draft).map_or(0, |i| i + 1);
            return (!t.ideas.is_empty()).then(|| Command::OfferIdea(next % t.ideas.len()));
        }
        if let Ok(n) = key.parse::<usize>() {
            return n
                .checked_sub(1)
                .filter(|i| *i < t.ideas.len())
                .map(Command::OfferIdea);
        }
    }
    let build = |mode: BuildMode| m.can_build(mode).then_some(Command::Build(mode));
    match key {
        "r" => m.roll.then_some(Command::Play(Action::Roll)),
        "e" => m.end_turn.then_some(Command::Play(Action::EndTurn)),
        "b" => m.buy_charter.then_some(Command::Play(Action::BuyCharter)),
        "w" => m.warden.then_some(Command::Play(Action::PlayWarden)),
        "s" => m.surveyor.then_some(Command::Play(Action::PlaySurveyor)),
        "1" => build(BuildMode::Causeway),
        "2" => build(BuildMode::Outpost),
        "3" => build(BuildMode::Citadel),
        "y" => m.accept.then_some(Command::Play(Action::AcceptTrade)),
        "n" => m.decline.then_some(Command::Play(Action::DeclineTrade)),
        "t" => s
            .trading
            .as_ref()
            .is_some_and(|t| t.blocked().is_none())
            .then_some(Command::ToggleOffer),
        "enter" => s.picks.offer.is_some().then_some(Command::OfferSend),
        "escape" => Some(Command::Cancel),
        _ => None,
    }
}

/// The kind of a log line the game stored, from its words (the engine's
/// own wording: "turn 3: ...", "player 1 offers player 0 ...", "player 0
/// accepts player 1's offer").
fn stored_kind(line: &str) -> LineKind {
    if line.starts_with("turn ") {
        LineKind::Turn
    } else if line.contains(" offers player ") || line.ends_with("'s offer") {
        LineKind::Trade
    } else {
        LineKind::Plain
    }
}

/// A game at the table.
pub struct Table<E: StorageEngine> {
    game: Game<E>,
    cast: Cast,
    opts: Options,
    log: Vec<LogLine>,
    keyboard: Option<PlayerId>,
    picks: Picks,
    status: Option<String>,
    bot_streak: (u32, usize),
    toast: Option<Toast>,
    terms: Option<(Bundle, Bundle)>,
}

impl<E: StorageEngine> Table<E> {
    /// A table for `game`, its log begun with the lines the game has stored.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn new(game: Game<E>, opts: Options) -> Result<Self> {
        let cast = Cast::new(&game.players()?);
        let log = game
            .log(LOG_KEPT)?
            .into_iter()
            .map(|line| LogLine {
                text: cast.name_players(&line, Style::PLAIN),
                player: cast.first_mentioned(&line),
                kind: stored_kind(&line),
                private: None,
            })
            .collect();
        // A game resumed with an offer pending shows it as fresh news.
        let pending = game.offer()?;
        let terms = pending.map(|o| (o.give, o.get));
        let toast = pending.map(|o| Toast {
            text: cast.name_players(
                &Event::Offered {
                    proposer: o.proposer,
                    responder: o.responder,
                    give: o.give,
                    get: o.get,
                }
                .to_string(),
                Style::PLAIN,
            ),
            news: TradeNews::Offered,
            player: o.proposer,
        });
        Ok(Self {
            game,
            cast,
            opts,
            log,
            keyboard: None,
            picks: Picks::default(),
            status: None,
            bot_streak: (0, 0),
            toast,
            terms,
        })
    }

    /// The game, read-only.
    #[must_use]
    pub const fn game(&self) -> &Game<E> {
        &self.game
    }

    /// How the table is run.
    #[must_use]
    pub const fn options(&self) -> &Options {
        &self.opts
    }

    /// The log.
    #[must_use]
    pub fn log(&self) -> &[LogLine] {
        &self.log
    }

    /// The human seats.
    #[must_use]
    pub fn humans(&self) -> Vec<PlayerId> {
        self.cast
            .players()
            .filter(|p| p.kind == SeatKind::Human)
            .map(|p| p.id)
            .collect()
    }

    fn is_bot(&self, p: PlayerId) -> bool {
        self.cast
            .players()
            .any(|i| i.id == p && i.kind == SeatKind::Bot)
    }

    /// Whether the turn limit has stopped the game.
    fn stopped(&self, turn: u32) -> bool {
        self.opts.max_turns.is_some_and(|m| turn > m)
    }

    /// Who moves next: a bot that is awaited first (as in the terminal
    /// game), else the first awaited human. `None` once the game is over.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn mover(&self) -> Result<Option<Mover>> {
        let state = self.game.turn_state()?;
        if state.phase == Phase::Over || self.stopped(state.turn) {
            return Ok(None);
        }
        let awaiting = self.game.awaiting()?;
        if let Some(&b) = awaiting.iter().find(|p| self.is_bot(**p)) {
            return Ok(Some(Mover::Bot(b)));
        }
        Ok(awaiting.first().map(|&p| Mover::Human(p)))
    }

    /// What the window shows now.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn screen(&self) -> Result<Screen> {
        let state = self.game.turn_state()?;
        if state.phase == Phase::Over {
            return Ok(Screen::Over(self.game.winner()?));
        }
        if self.stopped(state.turn) {
            return Ok(Screen::Over(None));
        }
        Ok(match self.mover()? {
            Some(Mover::Human(p)) if self.humans().len() > 1 && self.keyboard != Some(p) => {
                Screen::Handover(p)
            }
            _ => Screen::Board,
        })
    }

    /// Whose private information (hand, charters, private log notes) is
    /// shown: the only human, or with several humans the one who has taken
    /// the keyboard for their move (nobody's while bots move, as the next
    /// human may be someone else). Nobody's in a bots-only game, where
    /// [`Table::reveal`] shows everything instead.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn viewer(&self) -> Result<Option<PlayerId>> {
        let humans = self.humans();
        if let [only] = humans.as_slice() {
            return Ok(Some(*only));
        }
        Ok(match (self.screen()?, self.mover()?) {
            (Screen::Board, Some(Mover::Human(p))) => Some(p),
            _ => None,
        })
    }

    /// Whether everything is shown: in a bots-only game, or once it is over.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn reveal(&self) -> Result<bool> {
        Ok(self.humans().is_empty() || matches!(self.screen()?, Screen::Over(_)))
    }

    /// The human who may move now, with the keyboard.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn actor(&self) -> Result<Option<PlayerId>> {
        Ok(match (self.screen()?, self.mover()?) {
            (Screen::Board, Some(Mover::Human(p))) => Some(p),
            _ => None,
        })
    }

    /// The moves of the human who may move now (none if nobody may).
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn moves(&self) -> Result<Moves> {
        Ok(match self.actor()? {
            Some(p) => Moves::sort(&self.game.legal_actions(p)?),
            None => Moves::default(),
        })
    }

    /// The bot due to move, if the next move is a bot's.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn bot_due(&self) -> Result<Option<PlayerId>> {
        Ok(match self.mover()? {
            Some(Mover::Bot(b)) => Some(b),
            _ => None,
        })
    }

    /// Plays one bot move, if one is due. Returns whether a bot moved.
    ///
    /// # Errors
    ///
    /// A database error, or the bot choosing a move the engine refuses
    /// (a bug).
    pub fn step_bot(&mut self) -> Result<bool> {
        let Some(b) = self.bot_due()? else {
            return Ok(false);
        };
        let turn = self.game.turn_state()?.turn;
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
        self.record(&events);
        Ok(true)
    }

    /// Carries out `command` for the human at the keyboard. A move the
    /// rules refuse is reported in the status line, never as an error.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn command(&mut self, command: Command) -> Result<()> {
        if command == Command::TakeKeyboard {
            if let Screen::Handover(p) = self.screen()? {
                self.keyboard = Some(p);
                self.status = None;
            }
            return Ok(());
        }
        let Some(actor) = self.actor()? else {
            return Ok(());
        };
        let moves = Moves::sort(&self.game.legal_actions(actor)?);
        match command {
            Command::Play(action) => self.play(actor, &action)?,
            Command::Build(mode) => {
                self.picks.raid = None;
                self.picks.mode =
                    (self.picks.mode != Some(mode) && moves.can_build(mode)).then_some(mode);
            }
            Command::ToggleBounty => {
                self.picks.bounty_open = !self.picks.bounty_open && !moves.bounties.is_empty();
                self.picks.bounty.clear();
            }
            Command::BountyPick(r) => {
                if moves.bounty_allows(&self.picks.bounty, r) {
                    self.picks.bounty.push(r);
                }
                if let Some(action) = moves.bounty(&self.picks.bounty) {
                    self.play(actor, &action)?;
                }
            }
            Command::ToggleDecree => {
                self.picks.decree_open = !self.picks.decree_open && !moves.decrees.is_empty();
            }
            Command::BankGive(r) => {
                self.picks.bank_give = (self.picks.bank_give != Some(r)
                    && moves.bank_gives().contains(&r))
                .then_some(r);
            }
            Command::BankGet(get) => {
                if let Some(give) = self.picks.bank_give {
                    self.play(actor, &Action::BankTrade { give, get })?;
                }
            }
            Command::DiscardPick(r) => {
                if moves.discard_allows(&self.picks.discard, r) {
                    self.picks.discard[r] += 1;
                }
            }
            Command::DiscardUnpick(r) => {
                self.picks.discard[r] = self.picks.discard[r].saturating_sub(1);
            }
            Command::DiscardAuto => {
                self.picks.discard = Bundle::EMPTY;
                while let Some(r) = Resource::ALL
                    .into_iter()
                    .filter(|&r| moves.discard_allows(&self.picks.discard, r))
                    .max_by_key(|&r| {
                        let hand = self.game.hand(actor).unwrap_or_default();
                        (
                            hand[r].saturating_sub(self.picks.discard[r]),
                            std::cmp::Reverse(r),
                        )
                    })
                {
                    self.picks.discard[r] += 1;
                }
            }
            Command::DiscardConfirm => {
                let discard = self.picks.discard;
                self.play(actor, &Action::Discard(discard))?;
            }
            Command::Raid(victim) => {
                if let Some((tile, _)) = self.picks.raid.take() {
                    self.play(
                        actor,
                        &Action::MoveStorm {
                            tile,
                            victim: Some(victim),
                        },
                    )?;
                }
            }
            Command::Cancel => {
                self.picks = Picks::default();
                self.status = None;
            }
            Command::ToggleOffer
            | Command::OfferTo(_)
            | Command::OfferMore(..)
            | Command::OfferLess(..)
            | Command::OfferIdea(_)
            | Command::OfferSend => self.offer_command(actor, &command)?,
            Command::TakeKeyboard => {}
        }
        Ok(())
    }

    /// What `actor` may offer now (only the current player, in the main
    /// phase), with the trade assistant's ideas, and the bot's counsel from
    /// their seat (it judges other hands by public knowledge alone).
    fn trading(&self, actor: PlayerId) -> Result<Option<(Trading, TradeCounsel)>> {
        let state = self.game.turn_state()?;
        if state.phase != Phase::Main || state.current != actor {
            return Ok(None);
        }
        let counsel = TradeCounsel::read(&self.game, actor)?;
        let scores = self.game.scores()?;
        let known = self.game.knowledge()?;
        let offered = self.game.offers_made()?;
        // Read from the game, not remembered here: a resumed game keeps them.
        let declined = self.game.offers_declined()?;
        let mut partners: Vec<Partner> = scores
            .iter()
            .filter(|s| s.player != actor)
            .map(|s| Partner {
                player: s.player,
                name: self.cast.name(s.player),
                bot: self.is_bot(s.player),
                cards: s.cards,
                known: known
                    .get(&s.player)
                    .copied()
                    .unwrap_or_else(|| Knowledge::vague(s.cards)),
                yields: counsel.yields(s.player),
                asked: u32::try_from(offered.iter().filter(|q| **q == s.player).count())
                    .unwrap_or(u32::MAX),
                declined: declined
                    .iter()
                    .filter(|o| o.responder == s.player)
                    .map(|o| (o.give, o.get))
                    .collect(),
            })
            .collect();
        partners.sort_unstable_by_key(|p| p.player);
        let hand = self.game.hand(actor)?;
        let goals = match scores.iter().find(|s| s.player == actor) {
            Some(score) => self.goals(actor, score)?,
            None => Vec::new(),
        };
        let welcome = |p: &Partner, give: &Bundle, get: &Bundle| {
            !p.bot || counsel.may_welcome(p.player, give, get)
        };
        let ideas = assist::ideas(&hand, &goals, &partners, &welcome);
        let trading = Trading {
            player: actor,
            hand,
            partners,
            made: u32::try_from(offered.len()).unwrap_or(u32::MAX),
            goals,
            ideas,
        };
        Ok(Some((trading, counsel)))
    }

    /// What `p` can save cards for now, most valuable first: a citadel
    /// (with an outpost to upgrade), an outpost (with a free corner on their
    /// causeways), a charter (while the deck lasts) and a causeway (with a
    /// side to build on), each while pieces are left.
    fn goals(&self, p: PlayerId, score: &Score) -> Result<Vec<Goal>> {
        let mut goals = Vec::new();
        for goal in Goal::ALL {
            let open = match goal {
                Goal::Citadel => score.outposts > 0 && score.citadels < cost::CITADELS_PER_PLAYER,
                Goal::Outpost => {
                    score.outposts < cost::OUTPOSTS_PER_PLAYER
                        && !self.game.outpost_spots(p)?.is_empty()
                }
                Goal::Charter => self.game.deck_size()? > 0,
                Goal::Causeway => {
                    score.causeways < cost::CAUSEWAYS_PER_PLAYER
                        && !self.game.causeway_spots(p)?.is_empty()
                }
            };
            if open {
                goals.push(goal);
            }
        }
        Ok(goals)
    }

    /// Builds, or sends, the trade offer in the picker. An offer that
    /// cannot be sent is explained in the status line, and the draft kept.
    fn offer_command(&mut self, actor: PlayerId, command: &Command) -> Result<()> {
        let trading = self.trading(actor)?.map(|(t, _)| t);
        if let Command::OfferIdea(i) = *command {
            if let Some(d) = trading
                .as_ref()
                .filter(|t| t.blocked().is_none())
                .and_then(|t| t.idea_draft(i))
            {
                self.picks.offer = Some(d);
                self.status = None;
            }
            return Ok(());
        }
        if *command == Command::ToggleOffer {
            self.picks.offer = match (&self.picks.offer, &trading) {
                (None, Some(t)) => t.draft(),
                _ => None,
            };
            return Ok(());
        }
        let (Some(t), Some(draft)) = (trading, self.picks.offer.as_mut()) else {
            return Ok(());
        };
        match *command {
            Command::OfferTo(p) if t.cards_of(p).is_some() => draft.with = p,
            Command::OfferMore(side, r) if t.can_add(draft, side, r) => {
                draft.side_mut(side)[r] += 1;
            }
            Command::OfferLess(side, r) => {
                let bundle = draft.side_mut(side);
                bundle[r] = bundle[r].saturating_sub(1);
            }
            Command::OfferSend => match t.offer(draft) {
                Ok(action) => self.play(actor, &action)?,
                Err(reason) => self.status = Some(reason),
            },
            _ => {}
        }
        Ok(())
    }

    /// Handles a click on `spot` for the human at the keyboard.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn click(&mut self, spot: Spot) -> Result<()> {
        let Some(actor) = self.actor()? else {
            return Ok(());
        };
        let moves = Moves::sort(&self.game.legal_actions(actor)?);
        let phase = self.game.turn_state()?.phase;
        if !moves
            .clickable(phase == Phase::Main, self.picks.mode)
            .contains(spot)
        {
            return Ok(());
        }
        match moves.choose(spot) {
            Some(Choice::Play(action)) => self.play(actor, &action)?,
            Some(Choice::PickVictim(tile, victims)) => {
                self.picks.raid = Some((tile, victims));
            }
            None => {}
        }
        Ok(())
    }

    /// Plays `action` for `actor`: on success the events go to the log and
    /// the half-made choices are put away (the build mode stays while it
    /// still has somewhere to build); a refusal goes to the status line.
    fn play(&mut self, actor: PlayerId, action: &Action) -> Result<()> {
        match self.game.apply(actor, action) {
            Ok(events) => {
                self.record(&events);
                let mode = self.picks.mode;
                self.picks = Picks::default();
                self.status = None;
                if let (Some(mode), Some(p)) = (mode, self.actor()?)
                    && p == actor
                    && self.game.turn_state()?.phase == Phase::Main
                    && Moves::sort(&self.game.legal_actions(p)?).can_build(mode)
                {
                    self.picks.mode = Some(mode);
                }
                Ok(())
            }
            Err(e) if e.is_rule_violation() => {
                self.status = Some(self.cast.name_players(&e.to_string(), Style::PLAIN));
                Ok(())
            }
            Err(e) => Err(e.into()),
        }
    }

    /// Adds `events` to the log, with private notes for the players who may
    /// read them (as the terminal game prints them), and keeps the latest
    /// trade news for the toast.
    fn record(&mut self, events: &[Event]) {
        let accepted = events
            .iter()
            .any(|e| matches!(e, Event::OfferAccepted { .. }));
        for e in events {
            let raw = e.to_string();
            self.news(e, &raw);
            let kind = match e {
                Event::TurnBegan { .. } => LineKind::Turn,
                Event::Offered { .. }
                | Event::OfferAccepted { .. }
                | Event::OfferDeclined { .. } => LineKind::Trade,
                Event::Transferred { .. } if accepted => LineKind::Trade,
                _ => LineKind::Plain,
            };
            let private = match e {
                Event::CharterBought { player, kind } => {
                    Some((format!(" (it is a {kind})"), vec![*player]))
                }
                Event::Raided {
                    thief,
                    victim,
                    resource,
                } => Some((format!(" (1 {resource})"), vec![*thief, *victim])),
                _ => None,
            };
            self.log.push(LogLine {
                text: self.cast.name_players(&raw, Style::PLAIN),
                player: self.cast.first_mentioned(&raw),
                kind,
                private,
            });
        }
        let excess = self.log.len().saturating_sub(LOG_KEPT);
        self.log.drain(..excess);
    }

    /// Updates the trade news for event `e` (told as `raw`): an offer or
    /// its answer replaces it, and a new turn clears it.
    fn news(&mut self, e: &Event, raw: &str) {
        let (news, player, text) = match e {
            Event::TurnBegan { .. } => {
                self.toast = None;
                return;
            }
            Event::Offered {
                proposer,
                give,
                get,
                ..
            } => {
                self.terms = Some((*give, *get));
                (TradeNews::Offered, *proposer, raw.to_string())
            }
            Event::OfferAccepted { responder, .. } | Event::OfferDeclined { responder, .. } => {
                let news = if matches!(e, Event::OfferAccepted { .. }) {
                    TradeNews::Accepted
                } else {
                    TradeNews::Declined
                };
                let terms = self.terms.take();
                let text = terms.map_or_else(
                    || raw.to_string(),
                    |(give, get)| format!("{raw} of {give} for {get}"),
                );
                (news, *responder, text)
            }
            _ => return,
        };
        self.toast = Some(Toast {
            text: self.cast.name_players(&text, Style::PLAIN),
            news,
            player,
        });
    }

    /// The line telling the player what to do now (or whom the game
    /// waits for).
    fn hint(
        &self,
        state: &TurnState,
        actor: Option<PlayerId>,
        moves: &Moves,
        offer: Option<&Offer>,
    ) -> Result<String> {
        Ok(match (actor, self.mover()?) {
            (Some(p), _) if offer.is_some() => {
                offer.map_or_else(String::new, |o| self.answer_hint(p, o, moves))
            }
            (None, Some(Mover::Bot(b) | Mover::Human(b))) if offer.is_some() => {
                let o = offer.map_or(b, |o| o.proposer);
                let waiting = if self.is_bot(b) {
                    format!("player {b} is considering player {o}'s offer…")
                } else {
                    format!("Waiting for player {b} to answer player {o}'s offer.")
                };
                self.cast.name_players(&waiting, Style::PLAIN)
            }
            (Some(_), _) => text::hint(
                state.phase,
                moves,
                state.free_causeways,
                state.charter_played,
            ),
            (None, Some(Mover::Bot(b))) => format!("{} is playing…", self.cast.name(b)),
            (None, Some(Mover::Human(p))) => format!("Waiting for {}.", self.cast.name(p)),
            (None, None) => "The game is over.".to_string(),
        })
    }

    /// The terms of the offer made to `responder`, the player at the
    /// keyboard, and whether they can pay (said only to them).
    fn answer_hint(&self, responder: PlayerId, o: &Offer, moves: &Moves) -> String {
        let terms = format!(
            "{} offers you {} for {}",
            self.cast.name(o.proposer),
            text::bundle(&o.give),
            text::bundle(&o.get)
        );
        if moves.accept {
            return format!("{terms}: accept or decline.");
        }
        let hand = self.game.hand(responder).unwrap_or_default();
        let short: Vec<String> = Resource::ALL
            .into_iter()
            .filter(|&r| hand[r] < o.get[r])
            .map(|r| {
                if hand[r] == 0 {
                    format!("no {r}")
                } else {
                    format!("only {} {r}", hand[r])
                }
            })
            .collect();
        format!(
            "{terms}, but you hold {}: you can only decline.",
            short.join(" and ")
        )
    }

    /// Buttons for the moves without a control of their own, labelled with
    /// the action's own wording.
    fn other_moves(&self, moves: &Moves) -> Vec<(String, Action)> {
        moves
            .other
            .iter()
            .map(|a| {
                let label = text::sentence(&self.cast.name_players(&a.to_string(), Style::PLAIN));
                (label, a.clone())
            })
            .collect()
    }

    /// Reads everything the window draws.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let state = self.game.turn_state()?;
        let screen = self.screen()?;
        let viewer = self.viewer()?;
        let reveal = self.reveal()?;
        let actor = self.actor()?;
        let moves = self.moves()?;
        let board = BoardView::read(&self.game)?;
        let geometry = Geometry::new(&board);
        let mut clickable = moves.clickable(state.phase == Phase::Main, self.picks.mode);
        if self.picks.raid.is_some() {
            clickable.hexes.clear();
        }
        let scores = self.game.scores()?;
        let banner = if state.phase == Phase::Over {
            self.game.winner()?.and_then(|w| {
                let score = scores.iter().find(|s| s.player == w)?;
                Some(text::winner_banner(&self.cast.name(w), score))
            })
        } else {
            None
        };
        let seats = self.seats(&scores, &state, viewer, reveal);
        let holders = self.game.awards()?;
        let awards = Award::ALL
            .iter()
            .map(|a| (*a, holders.get(a).copied()))
            .collect();
        let shown = match (viewer, reveal) {
            (Some(p), _) => Some(p),
            (None, true) if screen == Screen::Board => Some(state.current),
            _ => None,
        };
        let hand = shown.map(|p| self.hand(p)).transpose()?;
        let offer = if state.phase == Phase::Offer {
            self.game.offer()?
        } else {
            None
        };
        let hint = self.hint(&state, actor, &moves, offer.as_ref())?;
        let other = self.other_moves(&moves);
        let log = self
            .log
            .iter()
            .map(|l| (l.shown_to(viewer, reveal), l.player, l.kind))
            .collect();
        let traded = actor.map(|p| self.trading(p)).transpose()?.flatten();
        let offer_preview = traded
            .as_ref()
            .map_or_else(Vec::new, |(t, counsel)| self.offer_preview(t, counsel));
        let trading = traded.map(|(t, _)| t);
        Ok(Snapshot {
            screen,
            board,
            geometry,
            clickable,
            turn: state.turn,
            phase: state.phase,
            current: state.current,
            dice: self.game.dice()?,
            seats,
            awards,
            bank: self.game.bank()?,
            deck: self.game.deck_size()?,
            hand,
            actor,
            moves,
            other,
            hint,
            log,
            offer,
            trading,
            offer_preview,
            toast: self.toast.clone(),
            seed: (reveal || self.humans().is_empty()).then_some(state.seed),
            banner,
            status: self.status.clone(),
            picks: self.picks.clone(),
            names: self
                .cast
                .players()
                .map(|p| (p.id, p.name.clone()))
                .collect(),
            saved_in: self.opts.saved_in.as_ref().map(|d| d.display().to_string()),
        })
    }

    /// The scores table, with points as `viewer` may see them.
    fn seats(
        &self,
        scores: &[Score],
        state: &TurnState,
        viewer: Option<PlayerId>,
        reveal: bool,
    ) -> Vec<SeatRow> {
        scores
            .iter()
            .map(|s| SeatRow {
                player: s.player,
                name: self.cast.name(s.player),
                kind: self
                    .cast
                    .players()
                    .find(|i| i.id == s.player)
                    .map_or(SeatKind::Bot, |i| i.kind),
                points: text::points(s, reveal || viewer == Some(s.player)),
                cards: s.cards,
                charters: s.charters,
                wardens: s.wardens,
                longest: s.longest_causeway,
                buildings: (s.outposts, s.citadels),
                current: s.player == state.current && state.phase != Phase::Over,
            })
            .collect()
    }

    /// What the offer being built would do for its proposer, and whether
    /// its partner can (and, a bot, would) pay, as far as the table knows.
    fn offer_preview(&self, t: &Trading, counsel: &TradeCounsel) -> Vec<Note> {
        let Some(d) = &self.picks.offer else {
            return Vec::new();
        };
        let partner = t.partner(d.with);
        let welcome = partner
            .filter(|p| p.bot && !d.give.is_empty() && !d.get.is_empty())
            .map(|p| counsel.may_welcome(p.player, &d.give, &d.get));
        assist::preview(&t.hand, &t.goals, &d.give, &d.get, partner, welcome)
    }

    /// Player `p`'s hand, charters, pieces left and bank rates.
    fn hand(&self, p: PlayerId) -> Result<Hand> {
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
        let mut charters: Vec<(CharterKind, bool)> = self
            .game
            .charters_held(p)?
            .into_iter()
            .map(|(_, kind, bought)| (kind, bought == state.turn))
            .collect();
        charters.sort_unstable();
        Ok(Hand {
            player: p,
            cards: self.game.hand(p)?,
            charters,
            pieces_left: (
                cost::OUTPOSTS_PER_PLAYER.saturating_sub(score.outposts),
                cost::CITADELS_PER_PLAYER.saturating_sub(score.citadels),
                cost::CAUSEWAYS_PER_PLAYER.saturating_sub(score.causeways),
            ),
            rates,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_lines_are_sorted_by_their_words() {
        assert_eq!(stored_kind("turn 3: player 1 to play"), LineKind::Turn);
        assert_eq!(
            stored_kind("player 1 offers player 0 1 clay for 1 salt"),
            LineKind::Trade
        );
        assert_eq!(
            stored_kind("player 0 accepts player 1's offer"),
            LineKind::Trade
        );
        assert_eq!(
            stored_kind("player 0 declines player 1's offer"),
            LineKind::Trade
        );
        assert_eq!(stored_kind("player 0 collects 2 salt"), LineKind::Plain);
    }
}
