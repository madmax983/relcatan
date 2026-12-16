//! The [`Game`]: a Relvar database holding one game, and the plumbing that
//! reads its state and writes changes back as single statements.

use std::collections::BTreeMap;

use relvar::{Assignment, Database, InMemoryEngine, Relation, StorageEngine, Tuple};

use crate::action::{Event, Phase};
use crate::board::{HarborKind, Island};
use crate::domain::{Bundle, CardId, CharterKind, PlayerId, Resource, Terrain, cost};
use crate::error::{GameError, Result};
use crate::knowledge::Knowledge;
use crate::rel::{boolean, get_bool, get_int, get_text, int, relation, row, text};
use crate::rng::Rng;
use crate::schema::{self, heading, names as n};

/// Whether a seat is played by a person or by the built-in bot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SeatKind {
    /// Moves come from the interface.
    Human,
    /// Moves come from [`crate::bot`].
    Bot,
}

impl SeatKind {
    /// The name stored in the `PLAYER` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Bot => "bot",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "human" => Some(Self::Human),
            "bot" => Some(Self::Bot),
            _ => None,
        }
    }
}

/// A seat at the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    /// Display name.
    pub name: String,
    /// Who plays it.
    pub kind: SeatKind,
}

impl Seat {
    /// A human seat.
    #[must_use]
    pub fn human(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: SeatKind::Human,
        }
    }

    /// A bot seat.
    #[must_use]
    pub fn bot(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: SeatKind::Bot,
        }
    }
}

/// Settings for a new game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Seeds the island layout, the charter deck and every roll.
    pub seed: u64,
    /// Two to four seats, in turn order.
    pub seats: Vec<Seat>,
}

impl Config {
    /// Fewest seats.
    pub const MIN_SEATS: usize = 2;
    /// Most seats.
    pub const MAX_SEATS: usize = 4;

    fn validate(&self) -> Result<()> {
        if !(Self::MIN_SEATS..=Self::MAX_SEATS).contains(&self.seats.len()) {
            return Err(GameError::Config(format!(
                "{} seats: a game needs {} to {}",
                self.seats.len(),
                Self::MIN_SEATS,
                Self::MAX_SEATS
            )));
        }
        if self.seats.iter().any(|s| s.name.trim().is_empty()) {
            return Err(GameError::Config("every seat needs a name".to_string()));
        }
        Ok(())
    }
}

/// A player, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerInfo {
    /// Seat number.
    pub id: PlayerId,
    /// Display name.
    pub name: String,
    /// Who plays it.
    pub kind: SeatKind,
}

/// The turn state: the single tuple of the `GAME` relvar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnState {
    /// Where the turn is.
    pub phase: Phase,
    /// Turn number (0 during setup, then 1, 2, ...).
    pub turn: u32,
    /// The player whose turn it is.
    pub current: PlayerId,
    /// Setup placements made so far (0 to twice the seats).
    pub setup_step: u32,
    /// Whether this turn's dice have been rolled.
    pub rolled: bool,
    /// Whether a charter was played this turn.
    pub charter_played: bool,
    /// Free causeways left from a surveyor.
    pub free_causeways: u32,
    /// The random generator, mid-sequence.
    pub rng: Rng,
    /// The game's seed.
    pub seed: u64,
    /// Sequence number of the next log line.
    pub next_log: i64,
}

impl TurnState {
    fn from_tuple(t: &Tuple) -> Result<Self> {
        let phase_name = get_text(t, "phase")?;
        Ok(Self {
            phase: Phase::parse(phase_name)
                .ok_or_else(|| GameError::Corrupt(format!("unknown phase {phase_name}")))?,
            turn: count(get_int(t, "turn")?)?,
            current: PlayerId(get_int(t, "current")?),
            setup_step: count(get_int(t, "setup_step")?)?,
            rolled: get_bool(t, "rolled")?,
            charter_played: get_bool(t, "charter_played")?,
            free_causeways: count(get_int(t, "free_causeways")?)?,
            // The generator's 64 bits are stored in an Int column as-is.
            rng: Rng::new(get_int(t, "rng")? as u64),
            seed: get_int(t, "seed")? as u64,
            next_log: get_int(t, "next_log")?,
        })
    }

    fn to_tuple(&self) -> Result<Tuple> {
        row(&[
            int("game_id", 1),
            text("phase", self.phase.name()),
            int("turn", i64::from(self.turn)),
            int("current", self.current.0),
            int("setup_step", i64::from(self.setup_step)),
            boolean("rolled", self.rolled),
            boolean("charter_played", self.charter_played),
            int("free_causeways", i64::from(self.free_causeways)),
            int("rng", self.rng.state() as i64),
            int("seed", self.seed as i64),
            int("next_log", self.next_log),
        ])
    }
}

fn count(n: i64) -> Result<u32> {
    u32::try_from(n).map_err(|_| GameError::Corrupt(format!("{n} is not a count")))
}

/// Every player's hand, the bank and what the table knows about each hand,
/// read together so transfers between them conserve cards by construction
/// and keep the table's knowledge in step with every card that moves.
///
/// Every change to a hand goes through [`Ledger::pay`],
/// [`Ledger::receive`], [`Ledger::transfer`] or [`Ledger::raid`], which
/// update the hand's [`Knowledge`] with the proved kernel functions and
/// then tighten it with the hand's new card count (public), so the `KNOWN`
/// relvar is written in the same statement as `HAND` (see
/// [`Game::commit`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Ledger {
    pub hands: BTreeMap<PlayerId, Bundle>,
    pub bank: Bundle,
    pub known: BTreeMap<PlayerId, Knowledge>,
}

impl Ledger {
    pub fn hand(&self, p: PlayerId) -> Bundle {
        self.hands.get(&p).copied().unwrap_or_default()
    }

    fn hand_mut(&mut self, p: PlayerId) -> Result<&mut Bundle> {
        self.hands
            .get_mut(&p)
            .ok_or_else(|| GameError::IllegalMove(format!("there is no player {p}")))
    }

    /// Updates what the table knows of `p`'s hand with `update`, then
    /// tightens it with the hand's card count (which everyone can see).
    fn learn(&mut self, p: PlayerId, update: impl FnOnce(&mut Knowledge)) -> Result<()> {
        let total = self.hand(p).total();
        let known = self.known.get_mut(&p).ok_or_else(|| {
            GameError::Corrupt(format!("the table knows nothing of player {p}'s hand"))
        })?;
        update(known);
        *known = known.tightened(total);
        Ok(())
    }

    /// `from` gives up `b`: the cards leave the hand.
    fn take(&mut self, from: PlayerId, b: &Bundle) -> Result<()> {
        let hand = self.hand_mut(from)?;
        *hand = hand.checked_sub(b).ok_or(GameError::CannotAfford {
            need: *b,
            have: *hand,
        })?;
        Ok(())
    }

    /// `to` is given `b`: the cards join the hand.
    fn give(&mut self, to: PlayerId, b: &Bundle) -> Result<()> {
        let hand = self.hand_mut(to)?;
        *hand = hand
            .checked_add(b)
            .ok_or_else(|| GameError::Corrupt("hand overflow".to_string()))?;
        Ok(())
    }

    /// Player `p` pays `b` to the bank, in public.
    pub fn pay(&mut self, p: PlayerId, b: &Bundle) -> Result<()> {
        self.take(p, b)?;
        self.bank = self
            .bank
            .checked_add(b)
            .ok_or_else(|| GameError::Corrupt("bank overflow".to_string()))?;
        self.learn(p, |k| k.lose(b))
    }

    /// The bank pays `b` to player `p`, in public.
    pub fn receive(&mut self, p: PlayerId, b: &Bundle) -> Result<()> {
        let bank = self.bank.checked_sub(b).ok_or(GameError::BankShort(*b))?;
        self.give(p, b)?;
        self.bank = bank;
        self.learn(p, |k| k.gain(b))
    }

    /// `from` gives `b` to `to`, in public.
    pub fn transfer(&mut self, from: PlayerId, to: PlayerId, b: &Bundle) -> Result<()> {
        self.take(from, b)?;
        self.give(to, b)?;
        self.learn(from, |k| k.lose(b))?;
        self.learn(to, |k| k.gain(b))
    }

    /// `from` gives one card of `r` to `to` without the table seeing which
    /// resource it is (a storm raid): their knowledge only blurs.
    pub fn raid(&mut self, from: PlayerId, to: PlayerId, r: Resource) -> Result<()> {
        let card = Bundle::of(r, 1);
        self.take(from, &card)?;
        self.give(to, &card)?;
        self.learn(from, Knowledge::lose_unseen)?;
        self.learn(to, Knowledge::gain_unseen)
    }

    /// The table learns that `p` holds exactly `amount` of `r` (after a
    /// decree, none). The rules must make it true; if the hand disagrees
    /// the state is corrupt, and nothing about the hand is said.
    pub fn reveal(&mut self, p: PlayerId, r: Resource, amount: u32) -> Result<()> {
        if self.hand(p)[r] != amount {
            return Err(GameError::Corrupt(format!(
                "a reveal of player {p}'s {r} does not match the hand"
            )));
        }
        self.learn(p, |k| k.reveal(r, amount))
    }

    /// The table sees that `p` holds at least `b` (they offered it).
    pub fn shows(&mut self, p: PlayerId, b: &Bundle) -> Result<()> {
        if !self.hand(p).covers(b) {
            return Err(GameError::CannotAfford {
                need: *b,
                have: self.hand(p),
            });
        }
        self.learn(p, |k| k.holds_at_least(b))
    }

    fn hand_relation(&self) -> Result<Relation> {
        let mut tuples = Vec::new();
        for (p, bundle) in &self.hands {
            for r in Resource::ALL {
                tuples.push(row(&[
                    int("player_id", p.0),
                    text("resource", r.name()),
                    int("amount", i64::from(bundle[r])),
                ])?);
            }
        }
        relation(heading(n::HAND), tuples)
    }

    fn known_relation(&self) -> Result<Relation> {
        schema::knowledge_relation(&self.known)
    }

    fn bank_relation(&self) -> Result<Relation> {
        let tuples = Resource::ALL
            .into_iter()
            .map(|r| {
                row(&[
                    text("resource", r.name()),
                    int("amount", i64::from(self.bank[r])),
                ])
            })
            .collect::<Result<Vec<_>>>()?;
        relation(heading(n::BANK), tuples)
    }
}

/// The changes one statement makes, gathered before they are written.
pub(crate) struct Changes {
    ops: Vec<(&'static str, Assignment)>,
    pub state: TurnState,
    pub ledger: Option<Ledger>,
    pub events: Vec<Event>,
}

impl Changes {
    pub const fn new(state: TurnState) -> Self {
        Self {
            ops: Vec::new(),
            state,
            ledger: None,
            events: Vec::new(),
        }
    }

    pub fn insert(&mut self, relvar: &'static str, tuple: Tuple) -> Result<()> {
        self.ops.push((
            relvar,
            Assignment::Insert(relation(heading(relvar), [tuple])?),
        ));
        Ok(())
    }

    pub fn delete(&mut self, relvar: &'static str, tuple: Tuple) -> Result<()> {
        self.ops.push((
            relvar,
            Assignment::Delete(relation(heading(relvar), [tuple])?),
        ));
        Ok(())
    }

    pub fn replace(&mut self, relvar: &'static str, rel: Relation) {
        self.ops.push((relvar, Assignment::Replace(rel)));
    }

    pub fn event(&mut self, e: Event) {
        self.events.push(e);
    }
}

/// One game of Tuple Isles, stored in a Relvar database.
///
/// Every piece of state — the island, hands, bank, buildings, the charter
/// deck, the turn and even the random generator — is a relvar. Every move
/// is one transaction of relational assignments, checked against the
/// schema's keys, foreign keys and database assertions before it commits.
pub struct Game<E: StorageEngine> {
    pub(crate) db: Database<E>,
}

impl Game<InMemoryEngine> {
    /// A new game held in memory.
    ///
    /// # Errors
    ///
    /// [`GameError::Config`] for a bad configuration; database errors are
    /// engine faults.
    pub fn new_in_memory(config: &Config) -> Result<Self> {
        Self::create(InMemoryEngine::new(), config)
    }
}

impl<E: StorageEngine> Game<E> {
    /// Starts a new game on an empty storage engine.
    ///
    /// # Errors
    ///
    /// [`GameError::Config`] for a bad configuration, or a database error
    /// (for example, the engine already holds a game).
    pub fn create(engine: E, config: &Config) -> Result<Self> {
        config.validate()?;
        let mut db = Database::new(engine);
        schema::create(&mut db)?;
        let island = Island::generate(config.seed);
        let initial = initial_state(&island, config)?;
        db.multiple_assign(initial)?;
        schema::install_assertions(&mut db)?;
        Ok(Self { db })
    }

    /// Reopens a saved game, registering again the assertions Relvar can
    /// only store by name and adding any relvar or constraint the save lacks
    /// (see [`schema::reconcile`]): a save from before trade offers gets the
    /// offer relvars, empty.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if the engine holds no game or only part of
    /// one; a database error if the stored state breaks a constraint.
    pub fn resume(engine: E) -> Result<Self> {
        Self::from_database(Database::new(engine))
    }

    /// Wraps a database that already holds a game (for example, one taken
    /// out with [`Game::into_database`] and changed with relational
    /// assignments in a test), reconciling its constraints as
    /// [`Game::resume`] does. Every constraint still applies to whatever was
    /// changed.
    ///
    /// # Errors
    ///
    /// As for [`Game::resume`].
    pub fn from_database(mut db: Database<E>) -> Result<Self> {
        if !db.relvar_exists(n::GAME) {
            return Err(GameError::Corrupt("no game is stored here".to_string()));
        }
        if let Some(name) = schema::required_relvar_names()
            .into_iter()
            .find(|name| !db.relvar_exists(name))
        {
            return Err(GameError::Corrupt(format!(
                "the stored game is incomplete (no {name} relvar)"
            )));
        }
        if db.query(n::GAME)?.cardinality() != 1 {
            return Err(GameError::Corrupt(
                "the stored game is incomplete (no turn state)".to_string(),
            ));
        }
        schema::reconcile(&mut db)?;
        Ok(Self { db })
    }

    /// Read access to the underlying database, for ad-hoc relational queries.
    #[must_use]
    pub const fn database(&self) -> &Database<E> {
        &self.db
    }

    /// Gives back the database.
    #[must_use]
    pub fn into_database(self) -> Database<E> {
        self.db
    }

    /// Reads relvar `name`.
    pub(crate) fn rel(&self, name: &str) -> Result<Relation> {
        Ok(self.db.query(name)?)
    }

    /// The turn state.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if the `GAME` relvar is not one valid tuple.
    pub fn turn_state(&self) -> Result<TurnState> {
        let game = self.rel(n::GAME)?;
        let t = game
            .tuples()
            .next()
            .ok_or_else(|| GameError::Corrupt("no turn state".to_string()))?;
        TurnState::from_tuple(t)
    }

    /// The players, in seat order.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if a stored player is malformed.
    pub fn players(&self) -> Result<Vec<PlayerInfo>> {
        let mut out = self
            .rel(n::PLAYER)?
            .tuples()
            .map(|t| {
                let kind = get_text(t, "kind")?;
                Ok(PlayerInfo {
                    id: PlayerId(get_int(t, "player_id")?),
                    name: get_text(t, "name")?.to_string(),
                    kind: SeatKind::parse(kind)
                        .ok_or_else(|| GameError::Corrupt(format!("unknown seat kind {kind}")))?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_by_key(|p| p.id);
        Ok(out)
    }

    /// Reads every hand, the bank and what the table knows of the hands.
    pub(crate) fn ledger(&self) -> Result<Ledger> {
        let mut hands: BTreeMap<PlayerId, Bundle> = BTreeMap::new();
        for t in self.rel(n::HAND)?.tuples() {
            let p = PlayerId(get_int(t, "player_id")?);
            let r = crate::queries::resource_named(get_text(t, "resource")?)?;
            hands.entry(p).or_default()[r] += crate::rel::get_count(t, "amount")?;
        }
        let bank = schema::bundle_from(&self.rel(n::BANK)?)?;
        Ok(Ledger {
            hands,
            bank,
            known: self.knowledge()?,
        })
    }

    /// What the whole table knows about every player's hand: for each
    /// resource, the hand holds between [`Knowledge::low`] and
    /// [`Knowledge::high`] cards of it. Built from public moves only (see
    /// ADR 0007), so any interface may show it to anyone.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if the stored knowledge is malformed.
    pub fn knowledge(&self) -> Result<BTreeMap<PlayerId, Knowledge>> {
        let mut known: BTreeMap<PlayerId, Knowledge> = BTreeMap::new();
        for t in self.rel(n::KNOWN)?.tuples() {
            let p = PlayerId(get_int(t, "player_id")?);
            let r = crate::queries::resource_named(get_text(t, "resource")?)?;
            let k = known.entry(p).or_default();
            k.low[r] = crate::rel::get_count(t, "low")?;
            k.high[r] = crate::rel::get_count(t, "high")?;
        }
        Ok(known)
    }

    /// What the whole table knows about player `p`'s hand (see
    /// [`Game::knowledge`]).
    ///
    /// # Errors
    ///
    /// [`GameError::IllegalMove`] if there is no player `p`;
    /// [`GameError::Corrupt`] if the stored knowledge is malformed.
    pub fn known(&self, p: PlayerId) -> Result<Knowledge> {
        self.knowledge()?
            .get(&p)
            .copied()
            .ok_or_else(|| GameError::IllegalMove(format!("there is no player {p}")))
    }

    /// The cards in player `p`'s hand.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if the stored hands are malformed.
    pub fn hand(&self, p: PlayerId) -> Result<Bundle> {
        Ok(self.ledger()?.hand(p))
    }

    /// The cards left in the bank.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if the stored bank is malformed.
    pub fn bank(&self) -> Result<Bundle> {
        schema::bundle_from(&self.rel(n::BANK)?)
    }

    /// The last `limit` lines of the game log, oldest first.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if a stored line is malformed.
    pub fn log(&self, limit: usize) -> Result<Vec<String>> {
        let mut lines = self
            .rel(n::LOG)?
            .tuples()
            .map(|t| Ok((get_int(t, "seq")?, get_text(t, "text")?.to_string())))
            .collect::<Result<Vec<_>>>()?;
        lines.sort_unstable();
        let skip = lines.len().saturating_sub(limit);
        Ok(lines.into_iter().skip(skip).map(|(_, l)| l).collect())
    }

    /// Writes `changes` as one statement: every assignment, the hands, bank
    /// and the table's knowledge of the hands if they changed, the turn
    /// state and a log line per event.
    pub(crate) fn commit(&mut self, mut changes: Changes) -> Result<Vec<Event>> {
        if let Some(ledger) = changes.ledger.take() {
            changes.replace(n::HAND, ledger.hand_relation()?);
            changes.replace(n::BANK, ledger.bank_relation()?);
            changes.replace(n::KNOWN, ledger.known_relation()?);
        }
        let turn = i64::from(changes.state.turn);
        for e in &changes.events {
            let line = row(&[
                int("seq", changes.state.next_log),
                int("turn", turn),
                text("text", &e.to_string()),
            ])?;
            changes.state.next_log += 1;
            changes.ops.push((
                n::LOG,
                Assignment::Insert(relation(heading(n::LOG), [line])?),
            ));
        }
        let game = relation(heading(n::GAME), [changes.state.to_tuple()?])?;
        changes.ops.push((n::GAME, Assignment::Replace(game)));
        self.db.multiple_assign(changes.ops)?;
        Ok(changes.events)
    }
}

/// The whole initial database: island, players, bank, deck and turn state,
/// as one multiple assignment (so every foreign key is checked on the
/// complete state).
#[allow(clippy::too_many_lines)] // one block per relvar; splitting it hides the shape
fn initial_state(island: &Island, config: &Config) -> Result<Vec<(&'static str, Relation)>> {
    let mut out: Vec<(&'static str, Relation)> = Vec::new();
    let mut put = |name: &'static str, tuples: Vec<Tuple>| -> Result<()> {
        out.push((name, relation(heading(name), tuples)?));
        Ok(())
    };

    put(
        n::RESOURCE,
        Resource::ALL
            .iter()
            .map(|r| row(&[text("resource", r.name())]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::TERRAIN_YIELD,
        Terrain::ALL
            .iter()
            .filter_map(|t| t.resource().map(|r| (t, r)))
            .map(|(t, r)| row(&[text("terrain", t.name()), text("resource", r.name())]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::TILE,
        island
            .hexes
            .iter()
            .map(|h| {
                row(&[
                    int("tile_id", h.id.0),
                    int("q", h.q),
                    int("r", h.r),
                    text("terrain", h.terrain.name()),
                ])
            })
            .collect::<Result<_>>()?,
    )?;
    put(
        n::TILE_TOKEN,
        island
            .hexes
            .iter()
            .filter_map(|h| h.token.map(|tok| (h.id, tok)))
            .map(|(id, tok)| row(&[int("tile_id", id.0), int("token", i64::from(tok))]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::VERTEX,
        island
            .corners
            .iter()
            .map(|c| row(&[int("vertex_id", c.id.0), int("x", c.x), int("y", c.y)]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::TILE_VERTEX,
        island
            .hexes
            .iter()
            .flat_map(|h| h.corners.iter().map(move |v| (h.id, *v)))
            .map(|(t, v)| row(&[int("tile_id", t.0), int("vertex_id", v.0)]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::EDGE,
        island
            .sides
            .iter()
            .map(|s| row(&[int("edge_id", s.id.0), int("a", s.a.0), int("b", s.b.0)]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::EDGE_END,
        island
            .sides
            .iter()
            .flat_map(|s| [(s.id, s.a), (s.id, s.b)])
            .map(|(e, v)| row(&[int("edge_id", e.0), int("vertex_id", v.0)]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::NEIGHBOR,
        island
            .sides
            .iter()
            .flat_map(|s| [(s.a, s.b), (s.b, s.a)])
            .map(|(v, w)| row(&[int("vertex_id", v.0), int("neighbor_id", w.0)]))
            .collect::<Result<_>>()?,
    )?;
    let mut any = Vec::new();
    let mut special = Vec::new();
    for h in &island.harbors {
        let side = island
            .sides
            .iter()
            .find(|s| s.id == h.edge)
            .ok_or_else(|| GameError::Corrupt(format!("harbor on unknown side {}", h.edge)))?;
        for v in [side.a, side.b] {
            match h.kind {
                HarborKind::Any => any.push(row(&[int("vertex_id", v.0)])?),
                HarborKind::Special(r) => {
                    special.push(row(&[int("vertex_id", v.0), text("resource", r.name())])?);
                }
            }
        }
    }
    put(n::HARBOR_ANY, any)?;
    put(n::HARBOR_SPECIAL, special)?;

    let seats: Vec<PlayerId> = (0..config.seats.len() as i64).map(PlayerId).collect();
    put(
        n::PLAYER,
        config
            .seats
            .iter()
            .zip(&seats)
            .map(|(s, p)| {
                row(&[
                    int("player_id", p.0),
                    text("name", s.name.trim()),
                    text("kind", s.kind.name()),
                ])
            })
            .collect::<Result<_>>()?,
    )?;
    // Everyone starts with no cards, and everyone can see that.
    let ledger = Ledger {
        hands: seats.iter().map(|&p| (p, Bundle::EMPTY)).collect(),
        bank: Bundle([cost::BANK_PER_RESOURCE; 5]),
        known: seats
            .iter()
            .map(|&p| (p, Knowledge::exact(Bundle::EMPTY)))
            .collect(),
    };
    out.push((n::HAND, ledger.hand_relation()?));
    out.push((n::KNOWN, ledger.known_relation()?));
    out.push((n::BANK, ledger.bank_relation()?));
    let mut put = |name: &'static str, tuples: Vec<Tuple>| -> Result<()> {
        out.push((name, relation(heading(name), tuples)?));
        Ok(())
    };
    put(n::BUILDING, Vec::new())?;
    put(n::CAUSEWAY, Vec::new())?;
    put(n::STORM, vec![row(&[int("tile_id", island.dunes().0)])?])?;

    // The deck: the charter kinds shuffled by a generator derived from the
    // seed, then numbered in deck order, so a card's id says nothing about
    // its kind (players may see ids, such as the size of the deck, but not
    // kinds they have not been shown).
    let mut kinds: Vec<CharterKind> = CharterKind::ALL
        .iter()
        .flat_map(|&k| std::iter::repeat_n(k, k.copies() as usize))
        .collect();
    // The same generator, carried on, is the game's dice and raids.
    let mut rng = Rng::new(config.seed);
    rng.shuffle(&mut kinds);
    let cards: Vec<(CardId, CharterKind)> = kinds
        .into_iter()
        .enumerate()
        .map(|(i, k)| (CardId(i as i64), k))
        .collect();
    put(
        n::CHARTER,
        cards
            .iter()
            .map(|(id, k)| row(&[int("card_id", id.0), text("kind", k.name())]))
            .collect::<Result<_>>()?,
    )?;
    put(
        n::DECK,
        cards
            .iter()
            .map(|(id, _)| row(&[int("card_id", id.0), int("position", id.0)]))
            .collect::<Result<_>>()?,
    )?;
    for name in [
        n::HELD,
        n::PLAYED,
        n::AWARD,
        n::DICE,
        n::DISCARD_DUE,
        n::WINNER,
        n::OFFER,
        n::OFFER_LINE,
        n::OFFERED,
        n::DECLINED,
    ] {
        put(name, Vec::new())?;
    }
    let state = TurnState {
        phase: Phase::SetupOutpost,
        turn: 0,
        current: PlayerId(0),
        setup_step: 0,
        rolled: false,
        charter_played: false,
        free_causeways: 0,
        rng,
        seed: config.seed,
        next_log: 1,
    };
    put(n::GAME, vec![state.to_tuple()?])?;
    put(
        n::LOG,
        vec![row(&[
            int("seq", 0),
            int("turn", 0),
            text("text", "the island rises from the sea; setup begins"),
        ])?],
    )?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(n: usize) -> Config {
        Config {
            seed: 1,
            seats: (0..n).map(|i| Seat::bot(format!("bot {i}"))).collect(),
        }
    }

    #[test]
    fn rejects_bad_seat_counts() {
        assert!(matches!(
            Game::new_in_memory(&config(1)),
            Err(GameError::Config(_))
        ));
        assert!(matches!(
            Game::new_in_memory(&config(5)),
            Err(GameError::Config(_))
        ));
    }

    #[test]
    fn rejects_blank_names() {
        let mut c = config(2);
        c.seats[1].name = "  ".to_string();
        assert!(matches!(Game::new_in_memory(&c), Err(GameError::Config(_))));
    }

    #[test]
    fn new_game_starts_in_setup() {
        let game = Game::new_in_memory(&config(3)).unwrap();
        let s = game.turn_state().unwrap();
        assert_eq!(s.phase, Phase::SetupOutpost);
        assert_eq!(s.current, PlayerId(0));
        assert_eq!(game.players().unwrap().len(), 3);
        assert_eq!(game.bank().unwrap(), Bundle([19; 5]));
        assert_eq!(game.hand(PlayerId(2)).unwrap(), Bundle::EMPTY);
        assert_eq!(game.log(10).unwrap().len(), 1);
    }

    #[test]
    fn ledger_moves_conserve_cards() {
        let mut l = Ledger {
            hands: [(PlayerId(0), Bundle::EMPTY), (PlayerId(1), Bundle::EMPTY)]
                .into_iter()
                .collect(),
            bank: Bundle([19; 5]),
            known: [PlayerId(0), PlayerId(1)]
                .into_iter()
                .map(|p| (p, Knowledge::exact(Bundle::EMPTY)))
                .collect(),
        };
        let b = Bundle::of(Resource::Clay, 3);
        l.receive(PlayerId(0), &b).unwrap();
        l.transfer(PlayerId(0), PlayerId(1), &Bundle::of(Resource::Clay, 1))
            .unwrap();
        l.pay(PlayerId(1), &Bundle::of(Resource::Clay, 1)).unwrap();
        assert_eq!(l.hand(PlayerId(0))[Resource::Clay], 2);
        assert_eq!(l.bank[Resource::Clay], 17);
        assert!(matches!(
            l.pay(PlayerId(1), &b),
            Err(GameError::CannotAfford { .. })
        ));
        assert!(matches!(
            l.receive(PlayerId(0), &Bundle::of(Resource::Salt, 20)),
            Err(GameError::BankShort(_))
        ));
        assert!(
            l.transfer(PlayerId(0), PlayerId(9), &Bundle::EMPTY)
                .is_err()
        );
    }
}
