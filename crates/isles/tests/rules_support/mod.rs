//! Shared helpers for the rule scenario tests: building targeted positions
//! straight into the relvars, island geometry, and checking that a refused
//! move left every relvar unchanged.
//!
//! Each `rules_*.rs` test crate uses a different subset, hence the
//! `dead_code` allowance.

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};

use isles::board::{HarborKind, Hex, Island};
use isles::rel::{boolean, int, relation, row, text};
use isles::rng::Rng;
use isles::schema::{heading, names as n, relvar_names};
use isles::{
    Action, Award, BuildingKind, Bundle, CharterKind, Config, EdgeId, Event, Game, GameError,
    Knowledge, Phase, PlayerId, Resource, Seat, TileId, VertexId,
};
use relvar::{Assignment, Database, DatabaseError, InMemoryEngine, Relation, Tuple};

/// The game type every test plays.
pub type G = Game<InMemoryEngine>;

/// Shorthand for a player.
pub const P0: PlayerId = PlayerId(0);
/// Shorthand for a player.
pub const P1: PlayerId = PlayerId(1);
/// Shorthand for a player.
pub const P2: PlayerId = PlayerId(2);
/// Shorthand for a player.
pub const P3: PlayerId = PlayerId(3);

/// A configuration of `players` bots.
pub fn config(seed: u64, players: usize) -> Config {
    Config {
        seed,
        seats: (0..players).map(|i| Seat::bot(format!("p{i}"))).collect(),
    }
}

/// A fresh game in setup.
pub fn new_game(seed: u64, players: usize) -> G {
    Game::new_in_memory(&config(seed, players)).unwrap()
}

/// The first awaiting player and their first legal action.
pub fn first_legal(game: &G) -> (PlayerId, Action) {
    let p = game.awaiting().unwrap()[0];
    let a = game.legal_actions(p).unwrap()[0].clone();
    (p, a)
}

/// A well-formed trade offer by `p`, chosen by `choice`: one card of a
/// resource `p` holds for one card of another, to another player. `None`
/// unless `p` is in their main phase with a card and an offer left this
/// turn. (Offers are never listed by `legal_actions`; random play uses this
/// to exercise them.)
pub fn some_offer(game: &G, p: PlayerId, choice: u64) -> Option<Action> {
    let s = game.turn_state().unwrap();
    if s.phase != Phase::Main
        || s.current != p
        || game.offers_made().unwrap().len() >= isles::cost::OFFERS_PER_TURN as usize
    {
        return None;
    }
    let hand = game.hand(p).unwrap();
    let held: Vec<Resource> = Resource::ALL.into_iter().filter(|&r| hand[r] > 0).collect();
    let give = *held.get(choice as usize % held.len().max(1))?;
    let others: Vec<Resource> = Resource::ALL.into_iter().filter(|&r| r != give).collect();
    let get = others[(choice / 7) as usize % others.len()];
    let seats = game.players().unwrap().len() as u64;
    let with = PlayerId(((p.0 as u64 + 1 + (choice / 31) % (seats - 1)) % seats) as i64);
    Some(Action::OfferTrade {
        with,
        give: Bundle::of(give, 1),
        get: Bundle::of(get, 1),
    })
}

/// Plays the whole setup with the first legal move each time.
pub fn play_setup(game: &mut G) {
    while matches!(
        game.turn_state().unwrap().phase,
        Phase::SetupOutpost | Phase::SetupCauseway
    ) {
        let (p, a) = first_legal(game);
        game.apply(p, &a).unwrap();
    }
}

/// Everything a move could change: the value of every relvar.
#[derive(Debug, PartialEq, Eq)]
pub struct Snapshot(Vec<(&'static str, Relation)>);

/// Reads every relvar.
pub fn snapshot<E: relvar::StorageEngine>(game: &Game<E>) -> Snapshot {
    Snapshot(
        relvar_names()
            .into_iter()
            .map(|name| (name, game.database().query(name).unwrap()))
            .collect(),
    )
}

/// Applies `action` for `p`, expects a rule violation, and checks that no
/// relvar changed. Returns the error.
pub fn refused(game: &mut G, p: PlayerId, action: &Action) -> GameError {
    let before = snapshot(game);
    let state = game.turn_state().unwrap();
    let err = match game.apply(p, action) {
        Ok(events) => panic!("{action:?} by {p} was accepted in {state:?}: {events:?}"),
        Err(e) => e,
    };
    assert!(err.is_rule_violation(), "{action:?}: {err}");
    assert_eq!(
        snapshot(game),
        before,
        "{action:?} changed the state: {err}"
    );
    err
}

/// Applies a move that must succeed.
pub fn ok(game: &mut G, p: PlayerId, action: &Action) -> Vec<Event> {
    match game.apply(p, action) {
        Ok(events) => events,
        Err(e) => panic!("{action:?} by {p} refused: {e}"),
    }
}

/// Every hand, in seat order.
pub fn hands(game: &G) -> Vec<Bundle> {
    game.players()
        .unwrap()
        .iter()
        .map(|p| game.hand(p.id).unwrap())
        .collect()
}

/// A player's total points (monuments included).
pub fn points(game: &G, p: PlayerId) -> u32 {
    game.scores()
        .unwrap()
        .into_iter()
        .find(|s| s.player == p)
        .unwrap()
        .total_points()
}

/// Asserts that bank plus hands hold 19 of each resource.
pub fn assert_conserved(game: &G) {
    let mut total = game.bank().unwrap();
    for h in hands(game) {
        total = total.checked_add(&h).unwrap();
    }
    assert_eq!(total, Bundle([19; 5]));
}

/// Asserts that every hand lies within what the table knows of it, and
/// that every known interval is ordered.
pub fn assert_knowledge_sound<E: relvar::StorageEngine>(game: &Game<E>) {
    let known = game.knowledge().unwrap();
    let players = game.players().unwrap();
    assert_eq!(known.len(), players.len(), "an interval per player");
    for info in players {
        let k = known[&info.id];
        let hand = game.hand(info.id).unwrap();
        assert!(k.high.covers(&k.low), "player {}: {k:?}", info.id);
        assert!(
            k.contains(&hand),
            "player {}: {hand} outside {k:?}",
            info.id
        );
    }
}

/// A generator state whose next two dice are `d1` and `d2`.
pub fn rng_for_dice(d1: u32, d2: u32) -> u64 {
    (1..1_000_000)
        .find(|&s| {
            let mut r = Rng::new(s);
            r.die() == d1 && r.die() == d2
        })
        .unwrap()
}

/// A generator state whose next roll sums to `sum`.
pub fn rng_for_sum(sum: u32) -> u64 {
    (1..1_000_000)
        .find(|&s| {
            let mut r = Rng::new(s);
            r.die() + r.die() == sum
        })
        .unwrap()
}

// ---- geometry ---------------------------------------------------------------

/// The island of a seed, with adjacency.
pub struct Geo {
    /// The island the game of this seed is built on.
    pub island: Island,
    adj: BTreeMap<VertexId, BTreeSet<VertexId>>,
}

impl Geo {
    /// The geometry of `seed`'s island.
    pub fn new(seed: u64) -> Self {
        let island = Island::generate(seed);
        let mut adj: BTreeMap<VertexId, BTreeSet<VertexId>> = BTreeMap::new();
        for s in &island.sides {
            adj.entry(s.a).or_default().insert(s.b);
            adj.entry(s.b).or_default().insert(s.a);
        }
        Self { island, adj }
    }

    /// Corners one side from `v`.
    pub fn neighbors(&self, v: VertexId) -> Vec<VertexId> {
        self.adj[&v].iter().copied().collect()
    }

    /// The side between two corners.
    pub fn edge(&self, a: VertexId, b: VertexId) -> EdgeId {
        self.island
            .sides
            .iter()
            .find(|s| (s.a == a && s.b == b) || (s.a == b && s.b == a))
            .unwrap_or_else(|| panic!("no side {a}-{b}"))
            .id
    }

    /// The two corners of a side.
    pub fn ends(&self, e: EdgeId) -> (VertexId, VertexId) {
        let s = self.island.sides[e.0 as usize];
        (s.a, s.b)
    }

    /// Sides touching `v`.
    pub fn edges_at(&self, v: VertexId) -> BTreeSet<EdgeId> {
        self.island
            .sides
            .iter()
            .filter(|s| s.a == v || s.b == v)
            .map(|s| s.id)
            .collect()
    }

    /// Hexes touching `v`.
    pub fn hexes_at(&self, v: VertexId) -> Vec<&Hex> {
        self.island
            .hexes
            .iter()
            .filter(|h| h.corners.contains(&v))
            .collect()
    }

    /// A hex by id.
    pub fn hex(&self, t: TileId) -> &Hex {
        &self.island.hexes[t.0 as usize]
    }

    /// The centre hex: all its corners are inland.
    pub fn centre(&self) -> &Hex {
        self.island
            .hexes
            .iter()
            .find(|h| h.q == 0 && h.r == 0)
            .unwrap()
    }

    /// The dunes.
    pub fn dunes(&self) -> TileId {
        self.island.dunes()
    }

    /// The sides along a path of corners.
    pub fn path_edges(&self, path: &[VertexId]) -> Vec<EdgeId> {
        path.windows(2).map(|w| self.edge(w[0], w[1])).collect()
    }

    /// `set` and every corner next to it.
    pub fn closed(&self, set: &BTreeSet<VertexId>) -> BTreeSet<VertexId> {
        let mut out = set.clone();
        for v in set {
            out.extend(self.neighbors(*v));
        }
        out
    }

    /// A simple path of `len` sides from `start` avoiding `avoid`.
    pub fn simple_path(
        &self,
        start: VertexId,
        len: usize,
        avoid: &BTreeSet<VertexId>,
    ) -> Option<Vec<VertexId>> {
        fn go(geo: &Geo, path: &mut Vec<VertexId>, len: usize, avoid: &BTreeSet<VertexId>) -> bool {
            if path.len() == len + 1 {
                return true;
            }
            let at = *path.last().unwrap();
            for w in geo.neighbors(at) {
                if avoid.contains(&w) || path.contains(&w) {
                    continue;
                }
                path.push(w);
                if go(geo, path, len, avoid) {
                    return true;
                }
                path.pop();
            }
            false
        }
        if avoid.contains(&start) {
            return None;
        }
        let mut path = vec![start];
        go(self, &mut path, len, avoid).then_some(path)
    }

    /// `k` corners, none in `avoid`, next to `avoid`, or next to each other.
    pub fn spread(&self, k: usize, avoid: &BTreeSet<VertexId>) -> Vec<VertexId> {
        let mut blocked = self.closed(avoid);
        let mut out = Vec::new();
        for c in &self.island.corners {
            if out.len() == k {
                break;
            }
            if blocked.contains(&c.id) {
                continue;
            }
            out.push(c.id);
            blocked.insert(c.id);
            blocked.extend(self.neighbors(c.id));
        }
        assert_eq!(out.len(), k, "not enough room for {k} spread corners");
        out
    }

    /// What an outpost at `v` collects in setup: one card per adjacent
    /// producing hex.
    pub fn starting_bundle(&self, v: VertexId) -> Bundle {
        let mut b = Bundle::EMPTY;
        for h in self.hexes_at(v) {
            if let Some(r) = h.terrain.resource() {
                b[r] += 1;
            }
        }
        b
    }

    /// The claims a roll of `sum` makes, computed from the geometry alone.
    pub fn expected_claims(
        &self,
        buildings: &[(VertexId, PlayerId, BuildingKind)],
        storm: TileId,
        sum: u32,
    ) -> BTreeMap<PlayerId, Bundle> {
        let mut out: BTreeMap<PlayerId, Bundle> = BTreeMap::new();
        for &(v, p, kind) in buildings {
            for h in self.hexes_at(v) {
                if h.id == storm || h.token != Some(sum) {
                    continue;
                }
                if let Some(r) = h.terrain.resource() {
                    out.entry(p).or_default()[r] += kind.yield_per_tile();
                }
            }
        }
        out
    }

    /// A producing hex, not the dunes, and a corner of it whose other
    /// hexes have a different token (so a roll of its token pays only it).
    pub fn lone_corner(&self, skip: &BTreeSet<TileId>) -> (TileId, VertexId) {
        for h in &self.island.hexes {
            if h.token.is_none() || skip.contains(&h.id) {
                continue;
            }
            for &v in &h.corners {
                let others_differ = self
                    .hexes_at(v)
                    .iter()
                    .all(|o| o.id == h.id || o.token != h.token);
                if others_differ {
                    return (h.id, v);
                }
            }
        }
        panic!("no lone corner")
    }

    /// Corners on a 3:1 harbor.
    pub fn any_harbor_corners(&self) -> Vec<VertexId> {
        self.harbor_corners(|k| k == HarborKind::Any)
    }

    /// Corners on the 2:1 harbor for `r`.
    pub fn special_harbor_corners(&self, r: Resource) -> Vec<VertexId> {
        self.harbor_corners(|k| k == HarborKind::Special(r))
    }

    fn harbor_corners(&self, want: impl Fn(HarborKind) -> bool) -> Vec<VertexId> {
        let mut out = Vec::new();
        for h in &self.island.harbors {
            if want(h.kind) {
                out.extend(<[VertexId; 2]>::from(self.ends(h.edge)));
            }
        }
        out
    }
}

/// Corners claimed so far by the lines and outposts of a scenario.
#[derive(Default)]
pub struct Room {
    pub used: BTreeSet<VertexId>,
    pub buildings: BTreeSet<VertexId>,
}

impl Room {
    /// A line of `len` sides through unused corners, starting at a corner
    /// where an outpost may stand.
    pub fn line(&mut self, geo: &Geo, len: usize) -> Vec<VertexId> {
        let blocked = geo.closed(&self.buildings);
        for c in &geo.island.corners {
            if self.used.contains(&c.id) || blocked.contains(&c.id) {
                continue;
            }
            if let Some(path) = geo.simple_path(c.id, len, &self.used) {
                self.used.extend(path.iter().copied());
                self.buildings.insert(path[0]);
                return path;
            }
        }
        panic!("no room for a line of {len}")
    }
}

/// A way for another player to build an outpost in the middle of `path`:
/// `(index, x, y)` where `path[index]` has a neighbour `x` off the path and
/// `y` (next to `x`) can hold that player's outpost.
pub fn breaker(geo: &Geo, path: &[VertexId], room: &Room) -> (usize, VertexId, VertexId) {
    for i in [3, 2, 4] {
        let v = path[i];
        for x in geo.neighbors(v) {
            if path.contains(&x) || room.used.contains(&x) {
                continue;
            }
            for y in geo.neighbors(x) {
                if y == v || room.used.contains(&y) || geo.closed(&room.buildings).contains(&y) {
                    continue;
                }
                return (i, x, y);
            }
        }
    }
    panic!("no way to break the line")
}

// ---- scenarios ------------------------------------------------------------------

/// A position written straight into the relvars of a fresh game.
///
/// Defaults: the main phase of turn 5, dice rolled, player 0 to play, the
/// storm on the dunes, empty hands and board, nobody holding anything. The
/// table knows only the size of each hand ([`Knowledge::vague`]) unless
/// [`Scenario::known`] says otherwise.
#[derive(Debug, Clone)]
pub struct Scenario {
    pub seed: u64,
    pub players: usize,
    pub buildings: Vec<(VertexId, PlayerId, BuildingKind)>,
    pub causeways: Vec<(EdgeId, PlayerId)>,
    pub hands: BTreeMap<PlayerId, Bundle>,
    /// What the table knows of a hand, where it is not just its size.
    pub known: BTreeMap<PlayerId, Knowledge>,
    pub phase: Phase,
    pub current: PlayerId,
    pub turn: u32,
    pub rolled: bool,
    pub charter_played: bool,
    pub free_causeways: u32,
    pub storm: Option<TileId>,
    pub held: Vec<(CharterKind, PlayerId, u32)>,
    pub played: Vec<(CharterKind, PlayerId)>,
    pub deck_top: Option<CharterKind>,
    pub deck_empty: bool,
    pub awards: Vec<(Award, PlayerId)>,
    pub discard_due: Vec<(PlayerId, u32)>,
    pub rng: Option<u64>,
    /// A pending offer from the current player: `(responder, give, get)`.
    pub offer: Option<(PlayerId, Bundle, Bundle)>,
    /// Players already offered a trade this turn, in order.
    pub offered: Vec<PlayerId>,
}

impl Scenario {
    /// An empty board in the main phase.
    pub const fn new(seed: u64, players: usize) -> Self {
        Self {
            seed,
            players,
            buildings: Vec::new(),
            causeways: Vec::new(),
            hands: BTreeMap::new(),
            known: BTreeMap::new(),
            phase: Phase::Main,
            current: P0,
            turn: 5,
            rolled: true,
            charter_played: false,
            free_causeways: 0,
            storm: None,
            held: Vec::new(),
            played: Vec::new(),
            deck_top: None,
            deck_empty: false,
            awards: Vec::new(),
            discard_due: Vec::new(),
            rng: None,
            offer: None,
            offered: Vec::new(),
        }
    }

    pub fn outpost(mut self, v: VertexId, p: PlayerId) -> Self {
        self.buildings.push((v, p, BuildingKind::Outpost));
        self
    }

    pub fn citadel(mut self, v: VertexId, p: PlayerId) -> Self {
        self.buildings.push((v, p, BuildingKind::Citadel));
        self
    }

    pub fn causeway(mut self, e: EdgeId, p: PlayerId) -> Self {
        self.causeways.push((e, p));
        self
    }

    /// Causeways along a path of corners.
    pub fn path(mut self, geo: &Geo, p: PlayerId, path: &[VertexId]) -> Self {
        for e in geo.path_edges(path) {
            self.causeways.push((e, p));
        }
        self
    }

    pub fn hand(mut self, p: PlayerId, b: Bundle) -> Self {
        self.hands.insert(p, b);
        self
    }

    /// What the table knows of `p`'s hand (it must contain the hand).
    pub fn known(mut self, p: PlayerId, k: Knowledge) -> Self {
        self.known.insert(p, k);
        self
    }

    pub const fn phase(mut self, phase: Phase) -> Self {
        self.phase = phase;
        self.rolled = !matches!(
            phase,
            Phase::Roll | Phase::SetupOutpost | Phase::SetupCauseway
        );
        self
    }

    pub const fn current(mut self, p: PlayerId) -> Self {
        self.current = p;
        self
    }

    pub const fn storm(mut self, t: TileId) -> Self {
        self.storm = Some(t);
        self
    }

    /// Player `p` holds a charter of `kind` bought on turn `bought`.
    pub fn held(mut self, kind: CharterKind, p: PlayerId, bought: u32) -> Self {
        self.held.push((kind, p, bought));
        self
    }

    pub fn played(mut self, kind: CharterKind, p: PlayerId) -> Self {
        self.played.push((kind, p));
        self
    }

    pub const fn top(mut self, kind: CharterKind) -> Self {
        self.deck_top = Some(kind);
        self
    }

    pub fn award(mut self, a: Award, p: PlayerId) -> Self {
        self.awards.push((a, p));
        self
    }

    /// The current player has offered `responder` `give` for `get`, and the
    /// game waits for the answer (the offer is counted among the turn's).
    pub fn offer(mut self, responder: PlayerId, give: Bundle, get: Bundle) -> Self {
        self.offer = Some((responder, give, get));
        self.offered.push(responder);
        self.phase = Phase::Offer;
        self.rolled = true;
        self
    }

    /// The current player already made an offer to `p` this turn.
    pub fn offered(mut self, p: PlayerId) -> Self {
        self.offered.push(p);
        self
    }

    /// The next roll sums to `sum`.
    pub fn next_roll(mut self, sum: u32) -> Self {
        self.rng = Some(rng_for_sum(sum));
        self
    }

    /// Writes the position; panics if the database refuses it.
    pub fn build(self) -> G {
        match self.try_build() {
            Ok(g) => g,
            Err(e) => panic!("scenario refused: {e}"),
        }
    }

    /// Writes the position as one multiple assignment.
    pub fn try_build(self) -> Result<G, DatabaseError> {
        let game = new_game(self.seed, self.players);
        let state = game.turn_state().unwrap();
        let geo = Geo::new(self.seed);
        let mut db = game.into_database();
        let assignments = self.assignments(&db, &geo, &state);
        db.multiple_assign(assignments)?;
        Ok(Game::from_database(db).unwrap())
    }

    // One block per relvar, in the order the reader expects; splitting it
    // would scatter the shape of the position.
    #[allow(clippy::too_many_lines)]
    fn assignments(
        &self,
        db: &Database<InMemoryEngine>,
        geo: &Geo,
        state: &isles::TurnState,
    ) -> Vec<(&'static str, Assignment)> {
        let rel = |name: &'static str, tuples: Vec<Tuple>| {
            (
                name,
                Assignment::Replace(relation(heading(name), tuples).unwrap()),
            )
        };
        let mut out = Vec::new();
        out.push(rel(
            n::BUILDING,
            self.buildings
                .iter()
                .map(|&(v, p, k)| {
                    row(&[
                        int("vertex_id", v.0),
                        int("player_id", p.0),
                        text("kind", k.name()),
                    ])
                    .unwrap()
                })
                .collect(),
        ));
        out.push(rel(
            n::CAUSEWAY,
            self.causeways
                .iter()
                .map(|&(e, p)| row(&[int("edge_id", e.0), int("player_id", p.0)]).unwrap())
                .collect(),
        ));
        let mut bank = Bundle([19; 5]);
        let mut hand_rows = Vec::new();
        for i in 0..self.players as i64 {
            let h = self.hands.get(&PlayerId(i)).copied().unwrap_or_default();
            bank = bank.checked_sub(&h).expect("hands exceed the supply");
            for r in Resource::ALL {
                hand_rows.push(
                    row(&[
                        int("player_id", i),
                        text("resource", r.name()),
                        int("amount", i64::from(h[r])),
                    ])
                    .unwrap(),
                );
            }
        }
        out.push(rel(n::HAND, hand_rows));
        let known: BTreeMap<PlayerId, Knowledge> = (0..self.players as i64)
            .map(PlayerId)
            .map(|p| {
                let total = self.hands.get(&p).map_or(0, Bundle::total);
                let k = self
                    .known
                    .get(&p)
                    .copied()
                    .unwrap_or_else(|| Knowledge::vague(total));
                (p, k)
            })
            .collect();
        out.push((
            n::KNOWN,
            Assignment::Replace(isles::schema::knowledge_relation(&known).unwrap()),
        ));
        out.push(rel(
            n::BANK,
            Resource::ALL
                .iter()
                .map(|r| {
                    row(&[
                        text("resource", r.name()),
                        int("amount", i64::from(bank[*r])),
                    ])
                    .unwrap()
                })
                .collect(),
        ));
        let storm = self.storm.unwrap_or_else(|| geo.dunes());
        out.push(rel(
            n::STORM,
            vec![row(&[int("tile_id", storm.0)]).unwrap()],
        ));

        // Charters: hand out the lowest unused card of each requested kind.
        let mut cards: Vec<(i64, CharterKind)> = db
            .query(n::CHARTER)
            .unwrap()
            .tuples()
            .map(|t| {
                (
                    t.get_typed::<i64>("card_id").unwrap(),
                    CharterKind::parse(isles::rel::text_of(t, "kind").unwrap()).unwrap(),
                )
            })
            .collect();
        cards.sort_unstable();
        let positions: BTreeMap<i64, i64> = db
            .query(n::DECK)
            .unwrap()
            .tuples()
            .map(|t| {
                (
                    t.get_typed::<i64>("card_id").unwrap(),
                    t.get_typed::<i64>("position").unwrap(),
                )
            })
            .collect();
        let mut used = BTreeSet::new();
        let mut take = |kind: CharterKind| {
            let (id, _) = *cards
                .iter()
                .find(|(id, k)| *k == kind && !used.contains(id))
                .expect("no card of that kind left");
            used.insert(id);
            id
        };
        let mut held_rows = Vec::new();
        for &(kind, p, bought) in &self.held {
            let id = take(kind);
            held_rows.push(
                row(&[
                    int("card_id", id),
                    int("player_id", p.0),
                    int("bought_turn", i64::from(bought)),
                ])
                .unwrap(),
            );
        }
        let mut played_rows = Vec::new();
        for &(kind, p) in &self.played {
            let id = take(kind);
            played_rows.push(
                row(&[
                    int("card_id", id),
                    int("player_id", p.0),
                    int("played_turn", 1),
                ])
                .unwrap(),
            );
        }
        let top = self.deck_top.map(&mut take);
        let mut deck_rows = Vec::new();
        for &(id, _) in &cards {
            if used.contains(&id) && Some(id) != top {
                continue;
            }
            if self.deck_empty {
                // Every remaining card goes to the last seat, bought on turn 0.
                held_rows.push(
                    row(&[
                        int("card_id", id),
                        int("player_id", self.players as i64 - 1),
                        int("bought_turn", 0),
                    ])
                    .unwrap(),
                );
                continue;
            }
            let pos = if Some(id) == top { -1 } else { positions[&id] };
            deck_rows.push(row(&[int("card_id", id), int("position", pos)]).unwrap());
        }
        out.push(rel(n::DECK, deck_rows));
        out.push(rel(n::HELD, held_rows));
        out.push(rel(n::PLAYED, played_rows));
        out.push(rel(
            n::AWARD,
            self.awards
                .iter()
                .map(|&(a, p)| row(&[text("award", a.name()), int("player_id", p.0)]).unwrap())
                .collect(),
        ));
        out.push(rel(
            n::DISCARD_DUE,
            self.discard_due
                .iter()
                .map(|&(p, k)| row(&[int("player_id", p.0), int("amount", i64::from(k))]).unwrap())
                .collect(),
        ));
        let mut offer_rows = Vec::new();
        let mut line_rows = Vec::new();
        if let Some((responder, give, get)) = self.offer {
            offer_rows.push(row(&[int("game_id", 1), int("responder", responder.0)]).unwrap());
            for (side, bundle) in [("give", give), ("get", get)] {
                for (r, k) in bundle.iter() {
                    line_rows.push(offer_line(side, r, i64::from(k)));
                }
            }
        }
        out.push(rel(n::OFFER, offer_rows));
        out.push(rel(n::OFFER_LINE, line_rows));
        out.push(rel(
            n::OFFERED,
            self.offered
                .iter()
                .enumerate()
                .map(|(i, p)| offered_row(i as i64 + 1, *p))
                .collect(),
        ));
        // A turn that has rolled shows its dice (any roll but a seven will do).
        out.push(rel(
            n::DICE,
            if self.rolled {
                vec![dice_row(2, 4)]
            } else {
                Vec::new()
            },
        ));
        let setup = matches!(self.phase, Phase::SetupOutpost | Phase::SetupCauseway);
        let rng = self.rng.unwrap_or_else(|| state.rng.state());
        out.push(rel(
            n::GAME,
            vec![
                row(&[
                    int("game_id", 1),
                    text("phase", self.phase.name()),
                    int("turn", if setup { 0 } else { i64::from(self.turn) }),
                    int("current", self.current.0),
                    int(
                        "setup_step",
                        if setup { 0 } else { 2 * self.players as i64 },
                    ),
                    boolean("rolled", self.rolled),
                    boolean("charter_played", self.charter_played),
                    int("free_causeways", i64::from(self.free_causeways)),
                    int("rng", rng as i64),
                    int("seed", self.seed as i64),
                    int("next_log", state.next_log),
                ])
                .unwrap(),
            ],
        ));
        out
    }
}

/// Takes the database out of `game`, lets `f` change it, and wraps it again.
pub fn edit(
    game: G,
    f: impl FnOnce(&mut Database<InMemoryEngine>) -> Result<(), DatabaseError>,
) -> Result<G, DatabaseError> {
    let mut db = game.into_database();
    f(&mut db)?;
    Ok(Game::from_database(db).unwrap())
}

/// The `GAME` tuple of a turn state.
pub fn game_row(s: &isles::TurnState) -> Tuple {
    row(&[
        int("game_id", 1),
        text("phase", s.phase.name()),
        int("turn", i64::from(s.turn)),
        int("current", s.current.0),
        int("setup_step", i64::from(s.setup_step)),
        boolean("rolled", s.rolled),
        boolean("charter_played", s.charter_played),
        int("free_causeways", i64::from(s.free_causeways)),
        int("rng", s.rng.state() as i64),
        int("seed", s.seed as i64),
        int("next_log", s.next_log),
    ])
    .unwrap()
}

/// An `OFFER_LINE` tuple of the pending offer.
pub fn offer_line(side: &str, r: Resource, amount: i64) -> Tuple {
    row(&[
        int("game_id", 1),
        text("side", side),
        text("resource", r.name()),
        int("amount", amount),
    ])
    .unwrap()
}

/// An `OFFERED` tuple: the `n`th offer of the turn went to `p`.
pub fn offered_row(n: i64, p: PlayerId) -> Tuple {
    row(&[int("offer_no", n), int("responder", p.0)]).unwrap()
}

/// The `DICE` tuple of a roll.
pub fn dice_row(d1: i64, d2: i64) -> Tuple {
    row(&[int("game_id", 1), int("d1", d1), int("d2", d2)]).unwrap()
}

/// Changes the turn state directly (for example, so the next roll is known),
/// keeping `DICE` in step with `rolled`.
pub fn set_state(game: G, f: impl FnOnce(&mut isles::TurnState)) -> G {
    let mut s = game.turn_state().unwrap();
    f(&mut s);
    let dice: Vec<Tuple> = match (s.rolled, game.dice().unwrap()) {
        (false, _) => Vec::new(),
        (true, Some((d1, d2))) => vec![dice_row(i64::from(d1), i64::from(d2))],
        (true, None) => vec![dice_row(2, 4)],
    };
    edit(game, |db| {
        let new = relation(heading(n::GAME), [game_row(&s)]).unwrap();
        let dice = relation(heading(n::DICE), dice).unwrap();
        db.multiple_assign([
            (n::GAME, Assignment::Replace(new)),
            (n::DICE, Assignment::Replace(dice)),
        ])
    })
    .unwrap()
}

/// Makes the next roll sum to `sum`.
pub fn rig_roll(game: G, sum: u32) -> G {
    set_state(game, |s| s.rng = Rng::new(rng_for_sum(sum)))
}

/// Bundles from `(resource, count)` pairs.
pub fn b(pairs: &[(Resource, u32)]) -> Bundle {
    Bundle::from_pairs(pairs)
}

/// A hand of `n` of every resource.
pub const fn plenty(n: u32) -> Bundle {
    Bundle([n; 5])
}
