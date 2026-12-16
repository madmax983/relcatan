//! A computer player: a deterministic heuristic bot.
//!
//! The bot never invents a move. [`choose`] asks [`Game::legal_actions`] for
//! the moves open to the seat, reads a snapshot of the board from the
//! relvars (`TILE`, `TILE_TOKEN`, `TILE_VERTEX`, `EDGE`, the harbors,
//! `BUILDING`, `CAUSEWAY`, `STORM`, its own hand, what the table knows of
//! every hand (`KNOWN`) and the scores) and scores the listed moves. Ties
//! go to the move listed first, and the scores are integers, so the same
//! state always gives the same move.
//!
//! The policy, phase by phase:
//!
//! - **Setup outpost:** the corner with the most pips, weighted towards
//!   scarce resources, new resources and harbors.
//! - **Setup causeway:** towards the best free corner it can reach.
//! - **Roll:** play a warden first if the storm sits on one of its hexes
//!   (or a warden would win the Wardens' Banner); otherwise roll.
//! - **Discard:** keep the cards closest to its goals (citadel, then
//!   outpost, charter and causeway).
//! - **Move storm:** the hex that hurts the points leader most and none of
//!   its own; raid the leader, else whoever holds most cards.
//! - **Main:** citadel, outpost, a causeway that takes the Grand Causeway,
//!   a useful bounty or a decree that surely collects enough (judged by
//!   what the table knows of the other hands), a bank trade that completes
//!   a build this turn, a trade offer to another player (see below), with more than 7
//!   cards a bank trade that brings a goal closer, a causeway towards a free
//!   corner (capped), a surveyor, a charter, a warden, and finally end the
//!   turn.
//! - **Offer** (when another player's offer awaits the bot's answer):
//!   accept if [`accepts_trade`] says so and it can pay; otherwise decline.
//!
//! **Proposing trades.** When the bot is one or two cards short of a goal
//! and holds cards that goal does not need, it offers one of them (or two,
//! for one card it lacks) to an opponent it has not asked this turn and who
//! is not close to winning. It only makes offers that bring its own goals
//! closer. The partner is chosen from public information alone: what the
//! whole table knows of their hand ([`crate::Knowledge`], ADR 0007), what
//! their buildings yield, and how the bot itself would answer in their
//! seat holding the cards the table knows they hold. It prefers a partner
//! who surely holds what it asks for, and never asks one who surely does
//! not. It never looks at another player's hand (it does not even keep
//! one), because an offer is public and choosing by the hand would tell
//! the table what that player holds; so some offers are still declined,
//! and the bot makes at most one offer a turn.
//! It never loops: each offer is recorded in `OFFERED` for the rest of the
//! turn, and the rules allow [`crate::cost::OFFERS_PER_TURN`] offers a turn.
//!
//! [`TradeCounsel`] lends the same public-information judgement to an
//! interface advising a human proposer (the desktop window's trade
//! assistant): whether a bot partner may welcome an offer, and what each
//! player's buildings yield.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use relvar::StorageEngine;

use crate::action::{Action, Phase};
use crate::board::{HarborKind, pips};
use crate::domain::{
    Award, BuildingKind, Bundle, EdgeId, PlayerId, Resource, Terrain, TileId, VertexId, cost,
};
use crate::error::{GameError, Result};
use crate::game::{Game, TurnState};
use crate::knowledge::Knowledge;
use crate::queries::{Offer, Score, longest_trail, resource_named};
use crate::rel::{get_count, get_int, get_text};
use crate::schema::names as n;

/// Chooses a move for `p`, who must be one of [`Game::awaiting`].
///
/// The move is one of the moves [`Game::legal_actions`] lists, or an
/// [`Action::OfferTrade`] (which `legal_actions` never lists, its variety
/// being unbounded); either way applying it succeeds. Answering a pending
/// offer, it accepts exactly when [`accepts_trade`] does and it can pay.
/// The same game state always gives the same move.
///
/// # Errors
///
/// A database error, or [`GameError::IllegalMove`] if `p` has no move.
pub fn choose<E: StorageEngine>(game: &Game<E>, p: PlayerId) -> Result<Action> {
    let legal = game.legal_actions(p)?;
    if legal.is_empty() {
        return Err(GameError::IllegalMove(format!("player {p} has no move")));
    }
    let phase = game.turn_state()?.phase;
    if phase == Phase::Offer {
        return answer(game, p, &legal);
    }
    // In the main phase a trade offer is open even when only one move is
    // listed.
    if legal.len() == 1 && phase != Phase::Main {
        return Ok(legal[0].clone());
    }
    let view = View::read(game, p)?;
    let pick = view.pick(&legal);
    Ok(pick.unwrap_or_else(|| fallback(&legal)))
}

/// The answer of responder `p` to the pending offer.
fn answer<E: StorageEngine>(game: &Game<E>, p: PlayerId, legal: &[Action]) -> Result<Action> {
    let accept = match game.offer()? {
        // The responder receives what the proposer gives, and pays what the
        // proposer gets.
        Some(Offer {
            proposer,
            give,
            get,
            ..
        }) => {
            legal.contains(&Action::AcceptTrade) && accepts_trade(game, p, proposer, &give, &get)?
        }
        None => false,
    };
    Ok(if accept {
        Action::AcceptTrade
    } else {
        Action::DeclineTrade
    })
}

/// Whether bot `responder` accepts a trade offered by `proposer`, in which
/// `responder` would receive `receive` and hand over `pay`.
///
/// For a pending [`Offer`], `receive` is the offer's `give` and `pay` its
/// `get`.
///
/// The bot accepts when it can pay, the proposer is not close to winning
/// (fewer than 8 public points), and the trade either brings its hand closer
/// to its building goals or gives it more cards without setting it back.
///
/// # Errors
///
/// A database error.
pub fn accepts_trade<E: StorageEngine>(
    game: &Game<E>,
    responder: PlayerId,
    proposer: PlayerId,
    receive: &Bundle,
    pay: &Bundle,
) -> Result<bool> {
    if responder == proposer {
        return Ok(false);
    }
    Ok(View::read(game, responder)?.accepts(proposer, receive, pay))
}

/// The bot's judgement of trade offers, from public information only, for
/// an interface advising a human proposer.
///
/// It is read from the proposer's seat ([`TradeCounsel::read`]), so the
/// only hand it holds is the proposer's own; every other hand is judged
/// by what the whole table knows of it ([`Knowledge`], ADR 0007), as the
/// bot does when it chooses its own trade partners. Showing its verdicts
/// to the proposer therefore reveals nothing hidden.
#[derive(Clone)]
pub struct TradeCounsel {
    view: View,
}

impl TradeCounsel {
    /// The counsel of `proposer`'s seat now.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn read<E: StorageEngine>(game: &Game<E>, proposer: PlayerId) -> Result<Self> {
        Ok(Self {
            view: View::read(game, proposer)?,
        })
    }

    /// Whether a bot in `partner`'s seat may accept being given `give` for
    /// `get`, as far as the table can tell: the bot's own answer rule
    /// ([`accepts_trade`]) applied to the cards the table knows `partner`
    /// surely holds plus what is asked for. `false` for a player not
    /// seated, or the proposer themself.
    #[must_use]
    pub fn may_welcome(&self, partner: PlayerId, give: &Bundle, get: &Bundle) -> bool {
        self.view
            .known
            .get(&partner)
            .is_some_and(|known| self.view.may_welcome(partner, known, give, get))
    }

    /// What `p`'s buildings yield of each resource, in pips per 36 rolls
    /// (citadels twice; the hex under the storm left out), indexed by
    /// [`Resource::index`]. The board is public.
    #[must_use]
    pub fn yields(&self, p: PlayerId) -> [u32; 5] {
        self.view.production(p)
    }
}

/// What the table knows of whether a partner holds the cards asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Holds {
    /// The table's lows cover them.
    Surely,
    /// The table's highs cover them, the lows do not.
    Maybe,
}

/// Public points from which a player is treated as about to win.
const NEAR_WIN: u32 = 8;

/// Value of a corner reached after 0, 1 or 2 further causeways (percent).
const REACH_DISCOUNT: [i64; 3] = [100, 55, 30];

/// The move to make when no rule applies: end the turn if possible,
/// otherwise the first listed move.
fn fallback(legal: &[Action]) -> Action {
    if legal.contains(&Action::EndTurn) {
        return Action::EndTurn;
    }
    legal.first().cloned().unwrap_or(Action::EndTurn)
}

/// The listed move with the highest score; the first one listed on ties.
fn best_by(legal: &[Action], mut score: impl FnMut(&Action) -> Option<i64>) -> Option<Action> {
    let mut best: Option<(i64, &Action)> = None;
    for a in legal {
        if let Some(s) = score(a)
            && best.is_none_or(|(b, _)| s > b)
        {
            best = Some((s, a));
        }
    }
    best.map(|(_, a)| a.clone())
}

/// Something the bot saves cards for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Goal {
    /// Upgrade an outpost.
    Citadel,
    /// Build an outpost.
    Outpost,
    /// Buy a charter.
    Charter,
    /// Build a causeway.
    Causeway,
}

impl Goal {
    /// Every goal, most important first.
    const ALL: [Self; 4] = [Self::Citadel, Self::Outpost, Self::Charter, Self::Causeway];

    /// What it costs.
    const fn cost(self) -> Bundle {
        match self {
            Self::Citadel => cost::CITADEL,
            Self::Outpost => cost::OUTPOST,
            Self::Charter => cost::CHARTER,
            Self::Causeway => cost::CAUSEWAY,
        }
    }

    /// How much it matters.
    const fn weight(self) -> i64 {
        match self {
            Self::Citadel => 4,
            Self::Outpost => 3,
            Self::Charter => 2,
            Self::Causeway => 1,
        }
    }
}

/// How close `hand` is to paying for the goals: for each goal, its weight
/// times the square of the fraction of its cost covered, plus its weight
/// again once it is fully covered. Squaring rewards finishing one goal over
/// spreading cards thinly.
fn goal_progress(hand: &Bundle, goals: &[Goal]) -> i64 {
    goals
        .iter()
        .map(|g| {
            let (c, w) = (g.cost(), g.weight());
            let total = i64::from(c.total());
            let covered: i64 = Resource::ALL
                .iter()
                .map(|&r| i64::from(hand[r].min(c[r])))
                .sum();
            let complete = if covered == total { 100 * w } else { 0 };
            w * 100 * covered * covered / (total * total) + complete
        })
        .sum()
}

/// What to keep when discarding, or how good a hand is: goal progress, then
/// (lightly) the number of cards.
fn hand_score(hand: &Bundle, goals: &[Goal]) -> i64 {
    goal_progress(hand, goals) * 10 + i64::from(hand.total())
}

/// Cards missing from `hand` to pay `target`.
fn deficit(hand: &Bundle, target: &Bundle) -> u32 {
    Resource::ALL
        .iter()
        .map(|&r| target[r].saturating_sub(hand[r]))
        .sum()
}

/// The first bank trade of a plan that pays for `target` this turn using
/// only cards `target` does not need, or `None` if no such plan exists (or
/// none is needed). `rates[r]` is the bank rate for giving `r`.
fn trade_plan(
    hand: &Bundle,
    target: &Bundle,
    rates: &[u32; 5],
    bank: &Bundle,
) -> Option<(Resource, Resource)> {
    let missing: Vec<(Resource, u32)> = Resource::ALL
        .iter()
        .map(|&r| (r, target[r].saturating_sub(hand[r])))
        .filter(|&(_, k)| k > 0)
        .collect();
    let needed: u32 = missing.iter().map(|&(_, k)| k).sum();
    if needed == 0 || missing.iter().any(|&(r, k)| bank[r] < k) {
        return None;
    }
    let spare = |r: Resource| hand[r].saturating_sub(target[r]);
    let capacity: u32 = Resource::ALL
        .iter()
        .map(|&r| spare(r) / rates[r.index()].max(1))
        .sum();
    if capacity < needed {
        return None;
    }
    // Give the resource that leaves the most spare afterwards.
    let give = Resource::ALL
        .into_iter()
        .filter(|&r| spare(r) >= rates[r.index()])
        .max_by_key(|&r| (spare(r) - rates[r.index()], std::cmp::Reverse(r)))?;
    Some((give, missing.first()?.0))
}

/// One bank trade of a card `target` does not need for a card it lacks,
/// whether or not it finishes paying for `target`.
fn shed_step(
    hand: &Bundle,
    target: &Bundle,
    rates: &[u32; 5],
    bank: &Bundle,
) -> Option<(Resource, Resource)> {
    let get = Resource::ALL
        .into_iter()
        .find(|&r| hand[r] < target[r] && bank[r] > 0)?;
    let spare = |r: Resource| hand[r].saturating_sub(target[r]);
    let give = Resource::ALL
        .into_iter()
        .filter(|&r| spare(r) >= rates[r.index()].max(1))
        .max_by_key(|&r| (spare(r) - rates[r.index()].max(1), std::cmp::Reverse(r)))?;
    Some((give, get))
}

/// A snapshot of everything the bot looks at, read once per decision.
#[derive(Clone)]
struct View {
    /// The seat deciding.
    me: PlayerId,
    /// The turn state.
    state: TurnState,
    /// Producing hexes: their resource and pips.
    tiles: BTreeMap<TileId, (Resource, u32)>,
    /// The hexes around each corner.
    corner_tiles: BTreeMap<VertexId, Vec<TileId>>,
    /// The corners of each hex.
    tile_corners: BTreeMap<TileId, Vec<VertexId>>,
    /// The two ends of each side.
    edges: BTreeMap<EdgeId, (VertexId, VertexId)>,
    /// The sides at each corner.
    corner_edges: BTreeMap<VertexId, Vec<EdgeId>>,
    /// Harbors by corner.
    harbors: BTreeMap<VertexId, HarborKind>,
    /// Buildings by corner.
    buildings: BTreeMap<VertexId, (PlayerId, BuildingKind)>,
    /// Causeways by side.
    causeways: BTreeMap<EdgeId, PlayerId>,
    /// The storm's hex.
    storm: TileId,
    /// The bot's own hand. Other hands are never kept: the bot judges them
    /// only by what the whole table knows ([`View::known`]).
    hand: Bundle,
    /// What the whole table knows of every hand (public).
    known: BTreeMap<PlayerId, Knowledge>,
    /// The bank.
    bank: Bundle,
    /// Every score.
    scores: BTreeMap<PlayerId, Score>,
    /// Award holders.
    awards: BTreeMap<Award, PlayerId>,
    /// Charters left in the deck.
    deck: usize,
    /// Scarcity weight of each resource (percent; 100 is average).
    weights: [i64; 5],
    /// The players the current player has made offers to this turn.
    offered: Vec<PlayerId>,
}

impl View {
    fn read<E: StorageEngine>(game: &Game<E>, me: PlayerId) -> Result<Self> {
        let mut terrain = BTreeMap::new();
        for t in game.rel(n::TILE)?.tuples() {
            let name = get_text(t, "terrain")?;
            let kind = Terrain::parse(name)
                .ok_or_else(|| GameError::Corrupt(format!("unknown terrain {name}")))?;
            terrain.insert(TileId(get_int(t, "tile_id")?), kind);
        }
        let mut tiles = BTreeMap::new();
        for t in game.rel(n::TILE_TOKEN)?.tuples() {
            let id = TileId(get_int(t, "tile_id")?);
            if let Some(r) = terrain.get(&id).and_then(|k| k.resource()) {
                tiles.insert(id, (r, pips(get_count(t, "token")?)));
            }
        }
        let mut corner_tiles: BTreeMap<VertexId, Vec<TileId>> = BTreeMap::new();
        let mut tile_corners: BTreeMap<TileId, Vec<VertexId>> = BTreeMap::new();
        for t in game.rel(n::TILE_VERTEX)?.tuples() {
            let tile = TileId(get_int(t, "tile_id")?);
            let v = VertexId(get_int(t, "vertex_id")?);
            corner_tiles.entry(v).or_default().push(tile);
            tile_corners.entry(tile).or_default().push(v);
        }
        for list in corner_tiles.values_mut() {
            list.sort_unstable();
        }
        for list in tile_corners.values_mut() {
            list.sort_unstable();
        }
        let mut edges = BTreeMap::new();
        let mut corner_edges: BTreeMap<VertexId, Vec<EdgeId>> = BTreeMap::new();
        for t in game.rel(n::EDGE)?.tuples() {
            let e = EdgeId(get_int(t, "edge_id")?);
            let (a, b) = (VertexId(get_int(t, "a")?), VertexId(get_int(t, "b")?));
            edges.insert(e, (a, b));
            corner_edges.entry(a).or_default().push(e);
            corner_edges.entry(b).or_default().push(e);
        }
        for list in corner_edges.values_mut() {
            list.sort_unstable();
        }
        let mut harbors = BTreeMap::new();
        for t in game.rel(n::HARBOR_ANY)?.tuples() {
            harbors.insert(VertexId(get_int(t, "vertex_id")?), HarborKind::Any);
        }
        for t in game.rel(n::HARBOR_SPECIAL)?.tuples() {
            let r = resource_named(get_text(t, "resource")?)?;
            harbors.insert(VertexId(get_int(t, "vertex_id")?), HarborKind::Special(r));
        }
        let mut buildings = BTreeMap::new();
        for t in game.rel(n::BUILDING)?.tuples() {
            let name = get_text(t, "kind")?;
            let kind = BuildingKind::parse(name)
                .ok_or_else(|| GameError::Corrupt(format!("unknown building {name}")))?;
            buildings.insert(
                VertexId(get_int(t, "vertex_id")?),
                (PlayerId(get_int(t, "player_id")?), kind),
            );
        }
        let mut causeways = BTreeMap::new();
        for t in game.rel(n::CAUSEWAY)?.tuples() {
            causeways.insert(
                EdgeId(get_int(t, "edge_id")?),
                PlayerId(get_int(t, "player_id")?),
            );
        }
        let ledger = game.ledger()?;
        let weights = scarcity_weights(&tiles);
        Ok(Self {
            me,
            state: game.turn_state()?,
            tiles,
            corner_tiles,
            tile_corners,
            edges,
            corner_edges,
            harbors,
            buildings,
            causeways,
            storm: game.storm()?,
            hand: ledger.hand(me),
            known: ledger.known,
            bank: ledger.bank,
            scores: game.scores()?.into_iter().map(|s| (s.player, s)).collect(),
            awards: game.awards()?,
            deck: game.deck_size()?,
            weights,
            offered: game.offers_made()?,
        })
    }

    /// Whether the bot, receiving `receive` from `proposer` and paying
    /// `pay`, accepts (see [`accepts_trade`]).
    fn accepts(&self, proposer: PlayerId, receive: &Bundle, pay: &Bundle) -> bool {
        self.accepts_as(self.me, &self.hand(), proposer, receive, pay)
    }

    /// The bot's answer rule for responder `who` holding `hand`: it accepts
    /// when it can pay, the proposer is not close to winning, and the trade
    /// brings `who`'s goals closer (or gives more cards without setting
    /// them back).
    fn accepts_as(
        &self,
        who: PlayerId,
        hand: &Bundle,
        proposer: PlayerId,
        receive: &Bundle,
        pay: &Bundle,
    ) -> bool {
        if proposer == who {
            return false;
        }
        let Some(after) = hand.checked_sub(pay).and_then(|h| h.checked_add(receive)) else {
            return false;
        };
        if self.score(proposer).map_or(0, Score::public_points) >= NEAR_WIN {
            return false;
        }
        let goals = self.goals_of(who);
        let before = goal_progress(hand, &goals);
        let gained = goal_progress(&after, &goals);
        gained > before || (receive.total() > pay.total() && gained >= before)
    }

    // ---- reading the board ------------------------------------------------

    const fn hand(&self) -> Bundle {
        self.hand
    }

    fn score(&self, p: PlayerId) -> Option<&Score> {
        self.scores.get(&p)
    }

    /// The corners joined to `v` by a side.
    fn neighbours(&self, v: VertexId) -> impl Iterator<Item = (EdgeId, VertexId)> + '_ {
        self.corner_edges
            .get(&v)
            .into_iter()
            .flatten()
            .filter_map(move |e| {
                let &(a, b) = self.edges.get(e)?;
                Some((*e, if a == v { b } else { a }))
            })
    }

    /// Whether an outpost could stand on `v` (the distance rule).
    fn is_free(&self, v: VertexId) -> bool {
        !self.buildings.contains_key(&v)
            && self
                .neighbours(v)
                .all(|(_, w)| !self.buildings.contains_key(&w))
    }

    /// Whether someone other than `p` has a building on `v`.
    fn blocked_for(&self, p: PlayerId, v: VertexId) -> bool {
        self.buildings.get(&v).is_some_and(|&(o, _)| o != p)
    }

    /// Corners `p`'s network reaches: their buildings and the ends of their
    /// causeways not built over by someone else.
    fn network(&self, p: PlayerId) -> BTreeSet<VertexId> {
        let mut out: BTreeSet<VertexId> = self
            .buildings
            .iter()
            .filter(|&(_, &(o, _))| o == p)
            .map(|(&v, _)| v)
            .collect();
        for (e, &o) in &self.causeways {
            if o != p {
                continue;
            }
            if let Some(&(a, b)) = self.edges.get(e) {
                out.extend(
                    <[VertexId; 2]>::from((a, b))
                        .into_iter()
                        .filter(|&v| !self.blocked_for(p, v)),
                );
            }
        }
        out
    }

    /// Free corners on `p`'s causeways (where they may build an outpost).
    fn outpost_spots(&self, p: PlayerId) -> BTreeSet<VertexId> {
        self.causeways
            .iter()
            .filter(|&(_, &o)| o == p)
            .filter_map(|(e, _)| self.edges.get(e))
            .flat_map(|&ab| <[VertexId; 2]>::from(ab))
            .filter(|&v| self.is_free(v))
            .collect()
    }

    /// Pieces of `p` on the board: outposts, citadels, causeways.
    fn pieces(&self, p: PlayerId) -> (u32, u32, u32) {
        self.score(p)
            .map_or((0, 0, 0), |s| (s.outposts, s.citadels, s.causeways))
    }

    /// Pips each resource yields `p` per 36 rolls (citadels twice), with the
    /// hex under the storm left out.
    fn production(&self, p: PlayerId) -> [u32; 5] {
        let mut out = [0; 5];
        for (v, &(o, kind)) in &self.buildings {
            if o != p {
                continue;
            }
            for t in self.corner_tiles.get(v).into_iter().flatten() {
                if *t == self.storm {
                    continue;
                }
                if let Some(&(r, pip)) = self.tiles.get(t) {
                    out[r.index()] += pip * kind.yield_per_tile();
                }
            }
        }
        out
    }

    /// Weighted pips of the hexes around `v`; the hex under the storm counts half.
    fn corner_yield(&self, v: VertexId) -> i64 {
        self.corner_tiles
            .get(&v)
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let &(r, pip) = self.tiles.get(t)?;
                let value = i64::from(pip) * self.weights[r.index()];
                Some(if *t == self.storm { value / 2 } else { value })
            })
            .sum()
    }

    /// How much an outpost on `v` is worth to the bot: pips weighted by
    /// scarcity, more for resources it does not produce yet, plus harbors.
    fn corner_value(&self, v: VertexId) -> i64 {
        self.corner_value_for(self.me, v)
    }

    /// How much an outpost on `v` is worth to player `p` (see
    /// [`View::corner_value`]).
    fn corner_value_for(&self, p: PlayerId, v: VertexId) -> i64 {
        let produced = self.production(p);
        let mut value = 0;
        let mut new_kinds = BTreeSet::new();
        let mut here = [0u32; 5];
        for t in self.corner_tiles.get(&v).into_iter().flatten() {
            let Some(&(r, pip)) = self.tiles.get(t) else {
                continue;
            };
            here[r.index()] += pip;
            let mut x = i64::from(pip) * self.weights[r.index()];
            if *t == self.storm {
                x /= 2;
            }
            if produced[r.index()] == 0 {
                x = x * 13 / 10;
                new_kinds.insert(r);
            }
            value += x;
        }
        value += 150 * new_kinds.len() as i64;
        value += match self.harbors.get(&v) {
            Some(HarborKind::Any) => 150,
            Some(HarborKind::Special(r)) => {
                if produced[r.index()] + here[r.index()] >= 5 {
                    350
                } else {
                    80
                }
            }
            None => 0,
        };
        value
    }

    /// The best value of a free corner reachable from `start` through at
    /// most `depth` further causeways, discounted by distance.
    fn reach_value(&self, start: VertexId, depth: usize) -> i64 {
        self.reach_value_for(self.me, start, depth)
    }

    /// [`View::reach_value`] for player `me`'s network.
    fn reach_value_for(&self, me: PlayerId, start: VertexId, depth: usize) -> i64 {
        if self.blocked_for(me, start) {
            return 0;
        }
        let mut best = 0;
        let mut seen = BTreeSet::from([start]);
        let mut queue = VecDeque::from([(start, 0usize)]);
        while let Some((v, d)) = queue.pop_front() {
            if self.is_free(v) {
                best = best.max(self.corner_value_for(me, v) * REACH_DISCOUNT[d] / 100);
            }
            if d >= depth || self.blocked_for(me, v) {
                continue;
            }
            for (e, w) in self.neighbours(v) {
                if self.causeways.get(&e).is_some_and(|&o| o != me) || !seen.insert(w) {
                    continue;
                }
                queue.push_back((w, d + 1));
            }
        }
        best
    }

    /// `p`'s longest trail if they also had a causeway on `extra`.
    fn trail_with(&self, p: PlayerId, extra: Option<EdgeId>) -> u32 {
        let pairs: Vec<(i64, i64)> = self
            .causeways
            .iter()
            .filter(|&(_, &o)| o == p)
            .map(|(e, _)| *e)
            .chain(extra)
            .filter_map(|e| self.edges.get(&e))
            .map(|&(a, b)| (a.0, b.0))
            .collect();
        longest_trail(&pairs, &|v| self.blocked_for(p, VertexId(v)))
    }

    /// Whether a causeway on `e` would win the bot the Grand Causeway.
    fn takes_grand_causeway(&self, e: EdgeId) -> bool {
        if self.awards.get(&Award::GrandCauseway) == Some(&self.me) {
            return false;
        }
        let best_other = self
            .scores
            .values()
            .filter(|s| s.player != self.me)
            .map(|s| s.longest_causeway)
            .max()
            .unwrap_or(0);
        let after = self.trail_with(self.me, Some(e));
        after >= cost::GRAND_CAUSEWAY_MIN && after > best_other
    }

    /// What a causeway on `e` is worth: the corners it opens up, plus a
    /// little for lengthening the bot's trail.
    fn causeway_value(&self, e: EdgeId) -> i64 {
        let Some(&(a, b)) = self.edges.get(&e) else {
            return 0;
        };
        let net = self.network(self.me);
        let new_end = match (net.contains(&a), net.contains(&b)) {
            (true, false) => Some(b),
            (false, true) => Some(a),
            _ => None,
        };
        let reach = new_end.map_or(0, |w| self.reach_value(w, 2));
        let before = self.trail_with(self.me, None);
        let after = self.trail_with(self.me, Some(e));
        reach + 40 * i64::from(after.saturating_sub(before))
    }

    /// Whether the bot wants to build causeways: it has outposts left but no
    /// corner to put one on, and has not already built too many.
    fn wants_causeway(&self) -> bool {
        let (outposts, citadels, causeways) = self.pieces(self.me);
        outposts < cost::OUTPOSTS_PER_PLAYER
            && causeways < cost::CAUSEWAYS_PER_PLAYER
            && causeways < 2 * (outposts + citadels) + 3
            && self.outpost_spots(self.me).is_empty()
    }

    /// Whether some free corner is within two causeways of `p`'s network.
    fn corner_in_reach(&self, p: PlayerId) -> bool {
        self.network(p)
            .into_iter()
            .any(|v| !self.blocked_for(p, v) && self.reach_value_for(p, v, 2) > 0)
    }

    /// The goals the bot pursues now, most important first.
    fn goals(&self) -> Vec<Goal> {
        self.goals_of(self.me)
    }

    /// The goals the bot would pursue in `p`'s seat: everything they depend
    /// on (pieces, free corners, the deck) is on the table.
    fn goals_of(&self, p: PlayerId) -> Vec<Goal> {
        let (outposts, citadels, causeways) = self.pieces(p);
        let spots = !self.outpost_spots(p).is_empty();
        let reachable = spots || self.corner_in_reach(p);
        Goal::ALL
            .into_iter()
            .filter(|g| match g {
                Goal::Citadel => outposts > 0 && citadels < cost::CITADELS_PER_PLAYER,
                Goal::Outpost => outposts < cost::OUTPOSTS_PER_PLAYER && reachable,
                Goal::Charter => self.deck > 0,
                Goal::Causeway => causeways < cost::CAUSEWAYS_PER_PLAYER && !spots && reachable,
            })
            .collect()
    }

    /// The bank rate for each resource the bot gives.
    fn rates(&self) -> [u32; 5] {
        let mine: Vec<VertexId> = self
            .buildings
            .iter()
            .filter(|&(_, &(o, _))| o == self.me)
            .map(|(&v, _)| v)
            .collect();
        let generic = mine
            .iter()
            .any(|v| self.harbors.get(v) == Some(&HarborKind::Any));
        Resource::ALL.map(|r| {
            let special = mine
                .iter()
                .any(|v| self.harbors.get(v) == Some(&HarborKind::Special(r)));
            crate::kernel::trade_rate(generic, special)
        })
    }

    /// The opponent with the most public points (then most cards, then the
    /// lowest seat).
    fn leader(&self) -> Option<PlayerId> {
        self.scores
            .values()
            .filter(|s| s.player != self.me)
            .max_by_key(|s| (s.public_points(), s.cards, std::cmp::Reverse(s.player)))
            .map(|s| s.player)
    }

    /// Whether one of the bot's buildings touches the hex under the storm.
    fn storm_hurts_me(&self) -> bool {
        self.tiles.contains_key(&self.storm)
            && self
                .tile_corners
                .get(&self.storm)
                .into_iter()
                .flatten()
                .any(|v| self.buildings.get(v).is_some_and(|&(o, _)| o == self.me))
    }

    /// Whether playing one more warden would win the bot the Wardens' Banner.
    fn warden_takes_banner(&self) -> bool {
        if self.awards.get(&Award::WardensBanner) == Some(&self.me) {
            return false;
        }
        let mine = self.score(self.me).map_or(0, |s| s.wardens) + 1;
        let best_other = self
            .scores
            .values()
            .filter(|s| s.player != self.me)
            .map(|s| s.wardens)
            .max()
            .unwrap_or(0);
        mine >= cost::WARDENS_BANNER_MIN && mine > best_other
    }

    // ---- choosing ----------------------------------------------------------

    fn pick(&self, legal: &[Action]) -> Option<Action> {
        match self.state.phase {
            Phase::SetupOutpost => best_by(legal, |a| match a {
                Action::BuildOutpost(v) => Some(self.corner_value(*v)),
                _ => None,
            }),
            Phase::SetupCauseway | Phase::FreeCauseways => self.pick_causeway(legal),
            Phase::Roll => Some(self.pick_roll(legal)),
            Phase::Discard => self.pick_discard(legal),
            Phase::MoveStorm => self.pick_storm(legal),
            Phase::Main => Some(self.pick_main(legal)),
            // Answered by `answer`, before a view is read.
            Phase::Offer | Phase::Over => None,
        }
    }

    fn pick_causeway(&self, legal: &[Action]) -> Option<Action> {
        best_by(legal, |a| match a {
            Action::BuildCauseway(e) => Some(
                self.causeway_value(*e)
                    + if self.takes_grand_causeway(*e) {
                        10_000
                    } else {
                        0
                    },
            ),
            _ => None,
        })
    }

    fn pick_roll(&self, legal: &[Action]) -> Action {
        let warden = legal.contains(&Action::PlayWarden)
            && (self.storm_hurts_me() || self.warden_takes_banner());
        if warden {
            Action::PlayWarden
        } else {
            Action::Roll
        }
    }

    fn pick_discard(&self, legal: &[Action]) -> Option<Action> {
        let hand = self.hand();
        let goals = self.goals();
        best_by(legal, |a| match a {
            Action::Discard(b) => hand.checked_sub(b).map(|kept| hand_score(&kept, &goals)),
            _ => None,
        })
    }

    fn pick_storm(&self, legal: &[Action]) -> Option<Action> {
        let leader = self.leader();
        let raid_order = |v: PlayerId| {
            let s = self.score(v);
            (
                i64::from(Some(v) == leader),
                i64::from(s.map_or(0, |s| s.cards)),
            )
        };
        best_by(legal, |a| {
            let Action::MoveStorm { tile, victim } = a else {
                return None;
            };
            let pip = i64::from(self.tiles.get(tile).map_or(0, |&(_, p)| p));
            let mut harm = 0;
            for v in self.tile_corners.get(tile).into_iter().flatten() {
                let Some(&(o, kind)) = self.buildings.get(v) else {
                    continue;
                };
                let k = i64::from(kind.yield_per_tile());
                harm += if o == self.me {
                    -1_000 * k
                } else if Some(o) == leader {
                    3 * pip * k
                } else {
                    pip * k
                };
            }
            // Choose the hex first, then among its victims the leader, then
            // whoever holds most cards.
            let raid = victim.map_or((0, 0), raid_order);
            let has_victim = i64::from(victim.is_some());
            Some(((harm * 4 + has_victim) * 2 + raid.0) * 100 + raid.1.min(99))
        })
    }

    fn pick_main(&self, legal: &[Action]) -> Action {
        self.main_build(legal)
            .or_else(|| self.main_charter_gain(legal))
            .or_else(|| self.main_trade(legal))
            .or_else(|| self.main_propose(legal))
            .or_else(|| self.main_shed(legal))
            .or_else(|| self.main_causeway(legal))
            .or_else(|| self.main_buy(legal))
            .or_else(|| self.main_warden(legal))
            .unwrap_or_else(|| fallback(legal))
    }

    /// Citadel, then outpost, then a causeway that takes the Grand Causeway.
    fn main_build(&self, legal: &[Action]) -> Option<Action> {
        best_by(legal, |a| match a {
            Action::BuildCitadel(v) => Some(self.corner_yield(*v)),
            _ => None,
        })
        .or_else(|| {
            best_by(legal, |a| match a {
                Action::BuildOutpost(v) => Some(self.corner_value(*v)),
                _ => None,
            })
        })
        .or_else(|| {
            best_by(legal, |a| match a {
                Action::BuildCauseway(e) if self.takes_grand_causeway(*e) => {
                    Some(self.causeway_value(*e))
                }
                _ => None,
            })
        })
    }

    /// A bounty or decree that brings the hand closer to its goals.
    fn main_charter_gain(&self, legal: &[Action]) -> Option<Action> {
        let hand = self.hand();
        let goals = self.goals();
        let now = hand_score(&hand, &goals);
        let bounty = best_by(legal, |a| match a {
            Action::PlayBounty(x, y) => {
                let mut h = hand;
                h[*x] += 1;
                h[*y] += 1;
                Some(hand_score(&h, &goals) - now)
            }
            _ => None,
        });
        if bounty.is_some() {
            return bounty;
        }
        // What a decree surely collects, by what the table knows of the
        // other hands (never the hands themselves).
        let decree = |r: Resource| -> Bundle {
            let taken = self
                .known
                .iter()
                .filter(|&(&q, _)| q != self.me)
                .map(|(_, k)| k.low[r])
                .sum();
            Bundle::of(r, taken)
        };
        best_by(legal, |a| match a {
            Action::PlayDecree(r) => {
                let gain = decree(*r);
                let h = hand.checked_add(&gain)?;
                (gain.total() >= 2).then(|| hand_score(&h, &goals) - now)
            }
            _ => None,
        })
    }

    /// What the bot may trade towards, most important first: a citadel, an
    /// outpost it has a corner for, a causeway it wants, and a charter (when
    /// nothing bigger is open, or when its hand is large).
    fn trade_targets(&self, legal: &[Action]) -> Vec<Bundle> {
        let (outposts, citadels, _) = self.pieces(self.me);
        let citadel = outposts > 0 && citadels < cost::CITADELS_PER_PLAYER;
        let outpost =
            outposts < cost::OUTPOSTS_PER_PLAYER && !self.outpost_spots(self.me).is_empty();
        let causeway = self.wants_causeway() && self.best_causeway_spot_value(legal) > 0;
        let charter = self.deck > 0 && ((!citadel && !outpost) || self.hand().total() > 7);
        [
            (citadel, cost::CITADEL),
            (outpost, cost::OUTPOST),
            (causeway, cost::CAUSEWAY),
            (charter, cost::CHARTER),
        ]
        .into_iter()
        .filter(|&(on, _)| on)
        .map(|(_, target)| target)
        .collect()
    }

    /// A bank trade, when trading completes a build this turn.
    fn main_trade(&self, legal: &[Action]) -> Option<Action> {
        let hand = self.hand();
        let rates = self.rates();
        self.trade_targets(legal).into_iter().find_map(|target| {
            let (give, get) = trade_plan(&hand, &target, &rates, &self.bank)?;
            let trade = Action::BankTrade { give, get };
            legal.contains(&trade).then_some(trade)
        })
    }

    /// A trade offer to another player for a card a goal lacks, when the
    /// bot is at most two cards short of it. Candidates come in
    /// [`View::trade_targets`] order, then [`offer_candidates`] order; each
    /// must bring the bot's goals closer. The first candidate that a
    /// partner surely can pay (and would welcome) is offered; failing that,
    /// the first one a partner may pay (see [`View::likely_partner`]).
    /// Partners are opponents not asked this turn and not close to winning.
    fn main_propose(&self, legal: &[Action]) -> Option<Action> {
        // One offer a turn: even the table's knowledge cannot always tell
        // whether a partner can pay, so the bot does not pester the table.
        if self.state.phase != Phase::Main || !self.offered.is_empty() {
            return None;
        }
        // Partners are judged from what the table can see: their points,
        // what it knows of their hands and what their buildings yield.
        // Never their hand: an offer is public, so choosing by the hand
        // would tell everyone what the partner holds.
        let partners: Vec<PlayerId> = self
            .scores
            .values()
            .filter(|s| {
                s.player != self.me
                    && !self.offered.contains(&s.player)
                    && s.public_points() < NEAR_WIN
            })
            .map(|s| s.player)
            .collect();
        if partners.is_empty() {
            return None;
        }
        let hand = self.hand();
        let goals = self.goals();
        let now = goal_progress(&hand, &goals);
        let mut fallback = None;
        for target in self.trade_targets(legal) {
            if !(1..=2).contains(&deficit(&hand, &target)) {
                continue;
            }
            for (give, get) in offer_candidates(&hand, &target) {
                let better = hand
                    .checked_sub(&give)
                    .and_then(|h| h.checked_add(&get))
                    .is_some_and(|after| goal_progress(&after, &goals) > now);
                if !better {
                    continue;
                }
                match self.likely_partner(&partners, &give, &get) {
                    Some((with, Holds::Surely)) => {
                        return Some(Action::OfferTrade { with, give, get });
                    }
                    Some((with, Holds::Maybe)) if fallback.is_none() => {
                        fallback = Some(Action::OfferTrade { with, give, get });
                    }
                    _ => {}
                }
            }
        }
        fallback
    }

    /// The partner most likely to accept giving `get` for `give`, judged
    /// only from public information: what the whole table knows of their
    /// hand ([`Knowledge`], built from public moves) and what their
    /// buildings yield. Never their hand itself.
    ///
    /// - Nobody whose hand surely cannot pay `get` (the table's highs do not
    ///   cover it) is asked, nor anyone who, as far as the table can tell,
    ///   would not welcome the trade ([`View::may_welcome`]).
    /// - Partners who surely hold `get` (the lows cover it) come first.
    ///   Partners who only may hold it must produce every resource asked
    ///   for.
    /// - Then partners whose buildings yield none of what is offered, then
    ///   those whose buildings yield most of what is asked; ties go to the
    ///   lower seat.
    fn likely_partner(
        &self,
        partners: &[PlayerId],
        give: &Bundle,
        get: &Bundle,
    ) -> Option<(PlayerId, Holds)> {
        partners
            .iter()
            .filter_map(|&p| {
                let known = self.known.get(&p)?;
                if !known.may_cover(get) || !self.may_welcome(p, known, give, get) {
                    return None;
                }
                let holds = if known.surely_covers(get) {
                    Holds::Surely
                } else {
                    Holds::Maybe
                };
                let yields = self.production(p);
                let asked = Resource::ALL.into_iter().filter(|&r| get[r] > 0);
                if holds == Holds::Maybe && asked.clone().any(|r| yields[r.index()] == 0) {
                    return None;
                }
                let score: u32 = asked.map(|r| yields[r.index()]).sum();
                let makes_what_is_offered = Resource::ALL
                    .into_iter()
                    .any(|r| give[r] > 0 && yields[r.index()] > 0);
                Some((holds, makes_what_is_offered, std::cmp::Reverse(score), p))
            })
            .min()
            .map(|(holds, .., p)| (p, holds))
    }

    /// Whether `p` would welcome being given `give` for `get`, as far as the
    /// table can tell: the bot answers in `p`'s place (with its own answer
    /// rule) holding what the table knows `p` surely holds, plus what is
    /// asked for (which `p` may hold).
    fn may_welcome(&self, p: PlayerId, known: &Knowledge, give: &Bundle, get: &Bundle) -> bool {
        let mut hand = known.low;
        for (r, k) in get.iter() {
            hand[r] = hand[r].max(k);
        }
        self.accepts_as(p, &hand, self.me, give, get)
    }

    /// With more than 7 cards (a 7 would cost half of them), one bank trade
    /// of spare cards towards a goal, even if it does not finish it. Every
    /// such trade shrinks the hand, so they cannot go on forever.
    fn main_shed(&self, legal: &[Action]) -> Option<Action> {
        let hand = self.hand();
        if hand.total() <= 7 {
            return None;
        }
        let rates = self.rates();
        self.trade_targets(legal).into_iter().find_map(|target| {
            let (give, get) = shed_step(&hand, &target, &rates, &self.bank)?;
            let trade = Action::BankTrade { give, get };
            legal.contains(&trade).then_some(trade)
        })
    }

    /// The value of the best causeway the bot could build, buildable now or
    /// not (any open side at its network).
    fn best_causeway_spot_value(&self, legal: &[Action]) -> i64 {
        let listed = legal
            .iter()
            .filter_map(|a| match a {
                Action::BuildCauseway(e) => Some(self.causeway_value(*e)),
                _ => None,
            })
            .max();
        listed.unwrap_or_else(|| {
            self.network(self.me)
                .into_iter()
                .filter(|&v| !self.blocked_for(self.me, v))
                .flat_map(|v| self.neighbours(v).map(|(e, _)| e).collect::<Vec<_>>())
                .filter(|e| !self.causeways.contains_key(e))
                .map(|e| self.causeway_value(e))
                .max()
                .unwrap_or(0)
        })
    }

    /// A causeway towards a free corner, or a surveyor for two, when the bot
    /// has nowhere to put an outpost.
    fn main_causeway(&self, legal: &[Action]) -> Option<Action> {
        if !self.wants_causeway() {
            return None;
        }
        let built = best_by(legal, |a| match a {
            Action::BuildCauseway(e) => Some(self.causeway_value(*e)).filter(|&v| v > 0),
            _ => None,
        });
        if built.is_some() {
            return built;
        }
        (legal.contains(&Action::PlaySurveyor) && self.best_causeway_spot_value(legal) > 0)
            .then_some(Action::PlaySurveyor)
    }

    /// Buy a charter unless it would break up a build that is nearly paid for.
    fn main_buy(&self, legal: &[Action]) -> Option<Action> {
        if !legal.contains(&Action::BuyCharter) {
            return None;
        }
        let hand = self.hand();
        let after = hand.checked_sub(&cost::CHARTER)?;
        let goals = self.goals();
        let spoils = goals
            .iter()
            .filter(|g| matches!(g, Goal::Citadel | Goal::Outpost))
            .any(|g| {
                let target = g.cost();
                let before = deficit(&hand, &target);
                before <= 2 && deficit(&after, &target) > before
            });
        (!spoils || hand.total() >= 8).then_some(Action::BuyCharter)
    }

    /// A warden, to move the storm onto the leader and raid a card.
    fn main_warden(&self, legal: &[Action]) -> Option<Action> {
        if !legal.contains(&Action::PlayWarden) {
            return None;
        }
        let worth_it = self.storm_hurts_me()
            || self.warden_takes_banner()
            || self
                .scores
                .values()
                .any(|s| s.player != self.me && s.cards > 0);
        worth_it.then_some(Action::PlayWarden)
    }
}

/// Offers towards `target`, best first: `(give, get)` pairs asking for one
/// card `target` lacks, giving cards it does not need: one for one, then two
/// for one. Resources are tried in [`Resource::ALL`] order, so the list is
/// deterministic. Empty when nothing is lacking or nothing is spare.
fn offer_candidates(hand: &Bundle, target: &Bundle) -> Vec<(Bundle, Bundle)> {
    let lacking: Vec<Resource> = Resource::ALL
        .into_iter()
        .filter(|&r| hand[r] < target[r])
        .collect();
    let spare = |r: Resource| hand[r].saturating_sub(target[r]);
    let spares: Vec<Resource> = Resource::ALL
        .into_iter()
        .filter(|&r| spare(r) > 0)
        .collect();
    let mut out = Vec::new();
    for &want in &lacking {
        let get = Bundle::of(want, 1);
        out.extend(spares.iter().map(|&r| (Bundle::of(r, 1), get)));
    }
    for &want in &lacking {
        let get = Bundle::of(want, 1);
        for (i, &a) in spares.iter().enumerate() {
            if spare(a) >= 2 {
                out.push((Bundle::of(a, 2), get));
            }
            for &b in &spares[i + 1..] {
                out.push((Bundle::from_pairs(&[(a, 1), (b, 1)]), get));
            }
        }
    }
    out
}

/// Weights each resource by how rare it is on this island: the average pips
/// per resource over its own pips, as a percentage clamped to 70..=160.
fn scarcity_weights(tiles: &BTreeMap<TileId, (Resource, u32)>) -> [i64; 5] {
    let mut totals = [0i64; 5];
    for &(r, pip) in tiles.values() {
        totals[r.index()] += i64::from(pip);
    }
    let sum: i64 = totals.iter().sum();
    totals.map(|t| (100 * sum / (5 * t.max(1))).clamp(70, 160))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Resource::{Clay, Copper, Grain, Salt, Timber};

    const ALL_GOALS: &[Goal] = &Goal::ALL;

    #[test]
    fn progress_prefers_a_finished_citadel() {
        let citadel = Bundle::from_pairs(&[(Grain, 2), (Copper, 3)]);
        let spread = Bundle::from_pairs(&[(Timber, 1), (Clay, 1), (Grain, 1), (Copper, 2)]);
        assert!(goal_progress(&citadel, ALL_GOALS) > goal_progress(&spread, ALL_GOALS));
    }

    #[test]
    fn progress_ignores_goals_not_pursued() {
        let hand = Bundle::from_pairs(&[(Timber, 1), (Clay, 1)]);
        assert_eq!(goal_progress(&hand, &[]), 0);
        assert!(goal_progress(&hand, ALL_GOALS) > 0);
    }

    #[test]
    fn deficit_counts_missing_cards() {
        let hand = Bundle::from_pairs(&[(Timber, 3), (Grain, 1)]);
        assert_eq!(deficit(&hand, &cost::OUTPOST), 2);
        assert_eq!(deficit(&hand, &Bundle::EMPTY), 0);
    }

    #[test]
    fn trade_plan_completes_a_build_from_spare_cards() {
        let hand = Bundle::from_pairs(&[(Timber, 5), (Clay, 1), (Salt, 1)]);
        let plan = trade_plan(&hand, &cost::OUTPOST, &[4; 5], &Bundle([19; 5]));
        assert_eq!(plan, Some((Timber, Grain)));
    }

    #[test]
    fn trade_plan_never_gives_away_what_the_target_needs() {
        // Four timber, but the outpost needs one of them: only three spare.
        let hand = Bundle::from_pairs(&[(Timber, 4), (Clay, 1), (Salt, 1)]);
        assert_eq!(
            trade_plan(&hand, &cost::OUTPOST, &[4; 5], &Bundle([19; 5])),
            None
        );
        // A 3:1 harbor makes the same hand enough.
        assert_eq!(
            trade_plan(&hand, &cost::OUTPOST, &[3; 5], &Bundle([19; 5])),
            Some((Timber, Grain))
        );
    }

    #[test]
    fn trade_plan_needs_two_trades_or_gives_up() {
        let hand = Bundle::from_pairs(&[(Timber, 9), (Clay, 1)]);
        // Needs salt and grain: 8 spare timber at 4:1 is exactly enough.
        assert_eq!(
            trade_plan(&hand, &cost::OUTPOST, &[4; 5], &Bundle([19; 5])),
            Some((Timber, Salt))
        );
        let short = Bundle::from_pairs(&[(Timber, 8), (Clay, 1)]);
        assert_eq!(
            trade_plan(&short, &cost::OUTPOST, &[4; 5], &Bundle([19; 5])),
            None
        );
    }

    #[test]
    fn trade_plan_respects_an_empty_bank_and_a_paid_target() {
        let hand = Bundle::from_pairs(&[(Timber, 5), (Clay, 1), (Salt, 1)]);
        let mut bank = Bundle([19; 5]);
        bank[Grain] = 0;
        assert_eq!(trade_plan(&hand, &cost::OUTPOST, &[4; 5], &bank), None);
        let paid = Bundle::from_pairs(&[(Timber, 1), (Clay, 1)]);
        assert_eq!(
            trade_plan(&paid, &cost::CAUSEWAY, &[4; 5], &Bundle([19; 5])),
            None
        );
    }

    #[test]
    fn shed_step_trades_spare_cards_towards_a_goal() {
        let hand = Bundle::from_pairs(&[(Timber, 6), (Clay, 3)]);
        assert_eq!(
            shed_step(&hand, &cost::CITADEL, &[4; 5], &Bundle([19; 5])),
            Some((Timber, Grain))
        );
        // Nothing spare enough to trade, or nothing missing.
        let thin = Bundle::from_pairs(&[(Timber, 3), (Clay, 3)]);
        assert_eq!(
            shed_step(&thin, &cost::CITADEL, &[4; 5], &Bundle([19; 5])),
            None
        );
        let paid = Bundle::from_pairs(&[(Grain, 2), (Copper, 3), (Timber, 4)]);
        assert_eq!(
            shed_step(&paid, &cost::CITADEL, &[4; 5], &Bundle([19; 5])),
            None
        );
    }

    #[test]
    fn offer_candidates_ask_for_what_is_lacking_and_give_what_is_spare() {
        // An outpost lacks grain; two timber and a copper are spare.
        let hand = Bundle::from_pairs(&[(Timber, 3), (Clay, 1), (Salt, 1), (Copper, 1)]);
        let grain = Bundle::of(Grain, 1);
        assert_eq!(
            offer_candidates(&hand, &cost::OUTPOST),
            vec![
                (Bundle::of(Timber, 1), grain),
                (Bundle::of(Copper, 1), grain),
                (Bundle::of(Timber, 2), grain),
                (Bundle::from_pairs(&[(Timber, 1), (Copper, 1)]), grain),
            ]
        );
        for (give, get) in offer_candidates(&hand, &cost::OUTPOST) {
            assert!(hand.covers(&give));
            assert!(Resource::ALL.iter().all(|&r| give[r] == 0 || get[r] == 0));
        }
        // Nothing spare, or nothing lacking: no offer.
        let none: [(Bundle, Bundle); 0] = [];
        assert_eq!(offer_candidates(&cost::CAUSEWAY, &cost::OUTPOST), none);
        assert_eq!(offer_candidates(&Bundle([2; 5]), &cost::OUTPOST), none);
    }

    #[test]
    fn scarce_resources_weigh_more() {
        let tiles: BTreeMap<TileId, (Resource, u32)> = [
            (TileId(0), (Timber, 5)),
            (TileId(1), (Timber, 5)),
            (TileId(2), (Clay, 1)),
            (TileId(3), (Salt, 3)),
            (TileId(4), (Grain, 3)),
            (TileId(5), (Copper, 3)),
        ]
        .into_iter()
        .collect();
        let w = scarcity_weights(&tiles);
        assert!(w[Clay.index()] > w[Salt.index()]);
        assert!(w[Salt.index()] > w[Timber.index()]);
        assert!(w.iter().all(|&x| (70..=160).contains(&x)));
    }

    #[test]
    fn best_by_keeps_the_first_of_equals() {
        let legal = [Action::Roll, Action::EndTurn, Action::BuyCharter];
        assert_eq!(
            best_by(&legal, |a| (*a != Action::BuyCharter).then_some(1)),
            Some(Action::Roll)
        );
        assert_eq!(best_by(&legal, |_| None), None);
        assert_eq!(fallback(&legal), Action::EndTurn);
        assert_eq!(fallback(&[Action::Roll]), Action::Roll);
    }
}
