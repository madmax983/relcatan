//! The game's questions, answered with relational algebra over the relvars.
//!
//! Each function reads the relvars it needs and combines them with Relvar's
//! operators (restrict, project, join, semijoin, difference, union, extend,
//! summarize). Only the final answer is turned into Rust values.

use std::collections::{BTreeMap, BTreeSet};

use relvar::algebra::Aggregation;
use relvar::{Relation, ScalarType, ScalarValue, StorageEngine, Tuple};

use crate::domain::{
    Award, BuildingKind, Bundle, CardId, CharterKind, EdgeId, PlayerId, Resource, TileId, VertexId,
};
use crate::error::{AlgebraExt, GameError, Result};
use crate::game::Game;
use crate::rel::{get_count, get_int, get_text, ints};
use crate::schema::names as n;

/// Parses a stored resource name exactly.
pub(crate) fn resource_named(name: &str) -> Result<Resource> {
    Resource::ALL
        .into_iter()
        .find(|r| r.name() == name)
        .ok_or_else(|| GameError::Corrupt(format!("unknown resource {name}")))
}

fn owned_by(p: PlayerId) -> impl Fn(&Tuple) -> bool {
    move |t| t.get_typed::<i64>("player_id") == Some(p.0)
}

fn not_owned_by(p: PlayerId) -> impl Fn(&Tuple) -> bool {
    move |t| t.get_typed::<i64>("player_id").is_some_and(|q| q != p.0)
}

/// A player's score.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Score {
    /// The player.
    pub player: PlayerId,
    /// Outposts on the board.
    pub outposts: u32,
    /// Citadels on the board.
    pub citadels: u32,
    /// Causeways on the board.
    pub causeways: u32,
    /// Monuments held (hidden from other players).
    pub monuments: u32,
    /// Awards held.
    pub awards: u32,
    /// Wardens played.
    pub wardens: u32,
    /// Charters held, of any kind.
    pub charters: u32,
    /// Cards in hand.
    pub cards: u32,
    /// Longest unbroken causeway.
    pub longest_causeway: u32,
}

impl Score {
    /// Points everyone can see.
    #[must_use]
    pub const fn public_points(&self) -> u32 {
        crate::kernel::victory_points(self.outposts, self.citadels, 0, self.awards)
    }

    /// Points including hidden monuments.
    #[must_use]
    pub const fn total_points(&self) -> u32 {
        crate::kernel::victory_points(self.outposts, self.citadels, self.monuments, self.awards)
    }
}

/// A trade offer waiting for an answer: the `OFFER` and `OFFER_LINE`
/// relvars, with the proposer read from `GAME` (always the current player).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offer {
    /// Who made the offer.
    pub proposer: PlayerId,
    /// Who must answer it.
    pub responder: PlayerId,
    /// What the proposer would give the responder.
    pub give: Bundle,
    /// What the proposer asks the responder for.
    pub get: Bundle,
}

impl<E: StorageEngine> Game<E> {
    /// The trade offer waiting for an answer, if any (only in the offer
    /// phase).
    ///
    /// # Errors
    ///
    /// A database or algebra error, or [`GameError::Corrupt`] for a
    /// malformed offer.
    pub fn offer(&self) -> Result<Option<Offer>> {
        let Some(t) = self.rel(n::OFFER)?.tuples().next().cloned() else {
            return Ok(None);
        };
        let lines = self.rel(n::OFFER_LINE)?;
        let side = |which: &'static str| -> Result<Bundle> {
            let rows = lines
                .restrict(move |t| crate::rel::text_of(t, "side") == Some(which))
                .project(&["resource", "amount"])
                .alg()?;
            crate::schema::bundle_from(&rows)
        };
        Ok(Some(Offer {
            proposer: self.turn_state()?.current,
            responder: PlayerId(get_int(&t, "responder")?),
            give: side(crate::schema::side::GIVE)?,
            get: side(crate::schema::side::GET)?,
        }))
    }

    /// The players the current player has made offers to this turn, in the
    /// order the offers were made (a player asked twice appears twice).
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn offers_made(&self) -> Result<Vec<PlayerId>> {
        let mut made = self
            .rel(n::OFFERED)?
            .tuples()
            .map(|t| Ok((get_int(t, "offer_no")?, PlayerId(get_int(t, "responder")?))))
            .collect::<Result<Vec<_>>>()?;
        // Relations are sets: order by the offer number.
        made.sort_unstable();
        Ok(made.into_iter().map(|(_, p)| p).collect())
    }

    /// The offers the current player made this turn that were declined,
    /// in the order they were made. Public: everyone saw them refused.
    ///
    /// # Errors
    ///
    /// A database or algebra error, or [`GameError::Corrupt`] for a
    /// malformed record.
    pub fn offers_declined(&self) -> Result<Vec<Offer>> {
        let proposer = self.turn_state()?.current;
        let lines = self.rel(n::DECLINED)?;
        let mut made = self
            .rel(n::OFFERED)?
            .tuples()
            .map(|t| Ok((get_int(t, "offer_no")?, PlayerId(get_int(t, "responder")?))))
            .collect::<Result<Vec<_>>>()?;
        made.sort_unstable();
        let mut out = Vec::new();
        for (no, responder) in made {
            let side = |which: &'static str| -> Result<Bundle> {
                let rows = lines
                    .restrict(move |t| {
                        crate::rel::text_of(t, "side") == Some(which)
                            && get_int(t, "offer_no").ok() == Some(no)
                    })
                    .project(&["resource", "amount"])
                    .alg()?;
                crate::schema::bundle_from(&rows)
            };
            let (give, get) = (
                side(crate::schema::side::GIVE)?,
                side(crate::schema::side::GET)?,
            );
            match (give.is_empty(), get.is_empty()) {
                (true, true) => {}
                (false, false) => out.push(Offer {
                    proposer,
                    responder,
                    give,
                    get,
                }),
                _ => {
                    return Err(GameError::Corrupt(format!(
                        "declined offer {no} has only one side"
                    )));
                }
            }
        }
        Ok(out)
    }

    /// Corners with a building.
    fn occupied(&self) -> Result<Relation> {
        self.rel(n::BUILDING)?.project(&["vertex_id"]).alg()
    }

    /// Corners where a new outpost would respect the distance rule: no
    /// building there or on a neighbouring corner.
    ///
    /// `VERTEX{vertex_id} MINUS occupied MINUS (occupied JOIN NEIGHBOR){neighbor_id AS vertex_id}`
    pub(crate) fn free_corners(&self) -> Result<Relation> {
        let occupied = self.occupied()?;
        let near = occupied
            .join(&self.rel(n::NEIGHBOR)?)
            .alg()?
            .project(&["neighbor_id"])
            .alg()?
            .rename(&[("neighbor_id", "vertex_id")])
            .alg()?;
        self.rel(n::VERTEX)?
            .project(&["vertex_id"])
            .alg()?
            .difference(&occupied)
            .alg()?
            .difference(&near)
            .alg()
    }

    /// Corners touched by `p`'s causeways.
    fn causeway_corners(&self, p: PlayerId) -> Result<Relation> {
        self.rel(n::CAUSEWAY)?
            .restrict(owned_by(p))
            .join(&self.rel(n::EDGE_END)?)
            .alg()?
            .project(&["vertex_id"])
            .alg()
    }

    /// Corners `p` may build a causeway from: their own buildings, and the
    /// ends of their causeways that no other player has built on.
    fn causeway_anchors(&self, p: PlayerId) -> Result<Relation> {
        let buildings = self.rel(n::BUILDING)?;
        let own = buildings
            .restrict(owned_by(p))
            .project(&["vertex_id"])
            .alg()?;
        let others = buildings
            .restrict(not_owned_by(p))
            .project(&["vertex_id"])
            .alg()?;
        let open_ends = self.causeway_corners(p)?.difference(&others).alg()?;
        own.union(&open_ends).alg()
    }

    /// Sides with no causeway that touch one of `corners`.
    fn open_sides_at(&self, corners: &Relation) -> Result<BTreeSet<EdgeId>> {
        let taken = self.rel(n::CAUSEWAY)?.project(&["edge_id"]).alg()?;
        let sides = self
            .rel(n::EDGE_END)?
            .matching(corners)
            .project(&["edge_id"])
            .alg()?
            .difference(&taken)
            .alg()?;
        Ok(ints(&sides, "edge_id")?.into_iter().map(EdgeId).collect())
    }

    /// Where `p` may build a causeway in normal play (ignoring cost and pieces).
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn causeway_spots(&self, p: PlayerId) -> Result<BTreeSet<EdgeId>> {
        self.open_sides_at(&self.causeway_anchors(p)?)
    }

    /// `p`'s outpost placed this setup round: the one no causeway of theirs
    /// touches yet.
    pub(crate) fn fresh_outpost(&self, p: PlayerId) -> Result<Relation> {
        self.rel(n::BUILDING)?
            .restrict(owned_by(p))
            .project(&["vertex_id"])
            .alg()?
            .difference(&self.causeway_corners(p)?)
            .alg()
    }

    /// Where `p` may place the setup causeway: a free side touching the
    /// outpost they just placed.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn setup_causeway_spots(&self, p: PlayerId) -> Result<BTreeSet<EdgeId>> {
        self.open_sides_at(&self.fresh_outpost(p)?)
    }

    /// Where an outpost may go during setup: any free corner.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn setup_outpost_spots(&self) -> Result<BTreeSet<VertexId>> {
        Ok(ints(&self.free_corners()?, "vertex_id")?
            .into_iter()
            .map(VertexId)
            .collect())
    }

    /// Where `p` may build an outpost in normal play (ignoring cost and
    /// pieces): free corners on one of their causeways.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn outpost_spots(&self, p: PlayerId) -> Result<BTreeSet<VertexId>> {
        let spots = self
            .free_corners()?
            .intersect(&self.causeway_corners(p)?)
            .alg()?;
        Ok(ints(&spots, "vertex_id")?
            .into_iter()
            .map(VertexId)
            .collect())
    }

    /// `p`'s buildings of one kind.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn buildings_of(&self, p: PlayerId, kind: BuildingKind) -> Result<BTreeSet<VertexId>> {
        let rel = self
            .rel(n::BUILDING)?
            .restrict(|t| owned_by(p)(t) && crate::rel::text_of(t, "kind") == Some(kind.name()));
        Ok(ints(&rel, "vertex_id")?.into_iter().map(VertexId).collect())
    }

    /// What each player collects when `roll` comes up, before the bank's
    /// supply is considered.
    ///
    /// ```text
    /// TILE_TOKEN WHERE token = roll
    ///   NOT MATCHING STORM
    ///   JOIN TILE{tile_id, terrain} JOIN TERRAIN_YIELD
    ///   JOIN TILE_VERTEX JOIN BUILDING
    ///   EXTEND amount := (kind = citadel ? 2 : 1)
    ///   {tile_id, vertex_id, player_id, resource, amount}
    ///   SUMMARIZE BY {player_id, resource} ADD SUM(amount) AS total
    /// ```
    ///
    /// The projection keeps `tile_id` and `vertex_id` before summing: without
    /// them, two equal claims (one outpost on two hexes of the same
    /// resource) would collapse into one tuple — relations are sets.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn production(&self, roll: u32) -> Result<BTreeMap<PlayerId, Bundle>> {
        let tiles = self.rel(n::TILE)?.project(&["tile_id", "terrain"]).alg()?;
        let claims = self
            .rel(n::TILE_TOKEN)?
            .restrict(|t| t.get_typed::<i64>("token") == Some(i64::from(roll)))
            .not_matching(&self.rel(n::STORM)?)
            .join(&tiles)
            .alg()?
            .join(&self.rel(n::TERRAIN_YIELD)?)
            .alg()?
            .join(&self.rel(n::TILE_VERTEX)?)
            .alg()?
            .join(&self.rel(n::BUILDING)?)
            .alg()?
            .extend("amount", ScalarType::Int, |t| {
                let kind = crate::rel::text_of(t, "kind")
                    .and_then(BuildingKind::parse)
                    .unwrap_or(BuildingKind::Outpost);
                ScalarValue::Int(i64::from(kind.yield_per_tile()))
            })
            .alg()?
            .project(&["tile_id", "vertex_id", "player_id", "resource", "amount"])
            .alg()?
            .summarize(
                &["player_id", "resource"],
                &[Aggregation::sum("total", "amount")],
            )
            .alg()?;
        let mut out: BTreeMap<PlayerId, Bundle> = BTreeMap::new();
        for t in claims.tuples() {
            let p = PlayerId(get_int(t, "player_id")?);
            let r = resource_named(get_text(t, "resource")?)?;
            out.entry(p).or_default()[r] += get_count(t, "total")?;
        }
        Ok(out)
    }

    /// What an outpost at `v` would collect during setup: one card per
    /// adjacent producing hex.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn starting_bundle(&self, v: VertexId) -> Result<Bundle> {
        let yields = self
            .rel(n::TILE_VERTEX)?
            .restrict(|t| t.get_typed::<i64>("vertex_id") == Some(v.0))
            .join(&self.rel(n::TILE)?.project(&["tile_id", "terrain"]).alg()?)
            .alg()?
            .join(&self.rel(n::TERRAIN_YIELD)?)
            .alg()?;
        let mut bundle = Bundle::EMPTY;
        for t in yields.tuples() {
            bundle[resource_named(get_text(t, "resource")?)?] += 1;
        }
        Ok(bundle)
    }

    /// The hex the storm is over.
    ///
    /// # Errors
    ///
    /// [`GameError::Corrupt`] if there is no storm.
    pub fn storm(&self) -> Result<TileId> {
        ints(&self.rel(n::STORM)?, "tile_id")?
            .first()
            .map(|&t| TileId(t))
            .ok_or_else(|| GameError::Corrupt("no storm".to_string()))
    }

    /// Players other than `p` with a building on hex `tile`.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn players_at(&self, tile: TileId, p: PlayerId) -> Result<BTreeSet<PlayerId>> {
        let at = self
            .rel(n::TILE_VERTEX)?
            .restrict(|t| t.get_typed::<i64>("tile_id") == Some(tile.0))
            .join(&self.rel(n::BUILDING)?.restrict(not_owned_by(p)))
            .alg()?
            .project(&["player_id"])
            .alg()?;
        Ok(ints(&at, "player_id")?.into_iter().map(PlayerId).collect())
    }

    /// The bank rate `p` gets when giving `give`.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn trade_rate(&self, p: PlayerId, give: Resource) -> Result<u32> {
        let mine = self.rel(n::BUILDING)?.restrict(owned_by(p));
        let generic = !mine.matching(&self.rel(n::HARBOR_ANY)?).is_empty();
        let special = !mine
            .matching(
                &self
                    .rel(n::HARBOR_SPECIAL)?
                    .restrict(|t| crate::rel::text_of(t, "resource") == Some(give.name())),
            )
            .is_empty();
        Ok(crate::kernel::trade_rate(generic, special))
    }

    /// Charters `p` holds, with when each was bought.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn charters_held(&self, p: PlayerId) -> Result<Vec<(CardId, CharterKind, u32)>> {
        let held = self
            .rel(n::HELD)?
            .restrict(owned_by(p))
            .join(&self.rel(n::CHARTER)?)
            .alg()?;
        let mut out = held
            .tuples()
            .map(|t| {
                let kind = get_text(t, "kind")?;
                Ok((
                    CardId(get_int(t, "card_id")?),
                    CharterKind::parse(kind)
                        .ok_or_else(|| GameError::Corrupt(format!("unknown charter {kind}")))?,
                    get_count(t, "bought_turn")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        out.sort_unstable();
        Ok(out)
    }

    /// Charters left in the deck.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn deck_size(&self) -> Result<usize> {
        Ok(self.rel(n::DECK)?.cardinality())
    }

    /// The top card of the deck.
    pub(crate) fn top_of_deck(&self) -> Result<Option<(CardId, i64)>> {
        let deck = self.rel(n::DECK)?;
        let mut top: Option<(CardId, i64)> = None;
        for t in deck.tuples() {
            let pos = get_int(t, "position")?;
            if top.is_none_or(|(_, best)| pos < best) {
                top = Some((CardId(get_int(t, "card_id")?), pos));
            }
        }
        Ok(top)
    }

    /// The holder of each award.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn awards(&self) -> Result<BTreeMap<Award, PlayerId>> {
        self.rel(n::AWARD)?
            .tuples()
            .map(|t| {
                let name = get_text(t, "award")?;
                let award = Award::parse(name)
                    .ok_or_else(|| GameError::Corrupt(format!("unknown award {name}")))?;
                Ok((award, PlayerId(get_int(t, "player_id")?)))
            })
            .collect()
    }

    /// Wardens each player has played.
    ///
    /// `PLAYED JOIN (CHARTER WHERE kind = warden) SUMMARIZE BY {player_id} ADD COUNT AS wardens`
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn wardens_played(&self) -> Result<BTreeMap<PlayerId, u32>> {
        let wardens = self
            .rel(n::CHARTER)?
            .restrict(|t| crate::rel::text_of(t, "kind") == Some(CharterKind::Warden.name()));
        let counts = self
            .rel(n::PLAYED)?
            .join(&wardens)
            .alg()?
            .summarize(&["player_id"], &[Aggregation::count("wardens")])
            .alg()?;
        counts
            .tuples()
            .map(|t| Ok((PlayerId(get_int(t, "player_id")?), get_count(t, "wardens")?)))
            .collect()
    }

    /// Each player's longest unbroken causeway: the longest trail through
    /// their causeways that uses each causeway once and does not pass
    /// through a corner another player has built on.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn longest_causeways(&self) -> Result<BTreeMap<PlayerId, u32>> {
        let mut ends: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
        for t in self.rel(n::EDGE)?.tuples() {
            ends.insert(get_int(t, "edge_id")?, (get_int(t, "a")?, get_int(t, "b")?));
        }
        let mut owner_at: BTreeMap<i64, i64> = BTreeMap::new();
        for t in self.rel(n::BUILDING)?.tuples() {
            owner_at.insert(get_int(t, "vertex_id")?, get_int(t, "player_id")?);
        }
        let mut by_player: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        for t in self.rel(n::CAUSEWAY)?.tuples() {
            let e = get_int(t, "edge_id")?;
            let ab = ends
                .get(&e)
                .copied()
                .ok_or_else(|| GameError::Corrupt(format!("causeway on unknown side {e}")))?;
            by_player
                .entry(get_int(t, "player_id")?)
                .or_default()
                .push(ab);
        }
        let mut out = BTreeMap::new();
        for p in self.players()? {
            let edges = by_player.get(&p.id.0).cloned().unwrap_or_default();
            let blocked = |v: i64| owner_at.get(&v).is_some_and(|&o| o != p.id.0);
            out.insert(p.id, longest_trail(&edges, &blocked));
        }
        Ok(out)
    }

    /// Every player's score.
    ///
    /// # Errors
    ///
    /// A database or algebra error.
    pub fn scores(&self) -> Result<Vec<Score>> {
        let buildings = self
            .rel(n::BUILDING)?
            .summarize(&["player_id", "kind"], &[Aggregation::count("pieces")])
            .alg()?;
        let causeways = self
            .rel(n::CAUSEWAY)?
            .summarize(&["player_id"], &[Aggregation::count("pieces")])
            .alg()?;
        let held = self.rel(n::HELD)?.join(&self.rel(n::CHARTER)?).alg()?;
        let awards = self.awards()?;
        let wardens = self.wardens_played()?;
        let longest = self.longest_causeways()?;
        let ledger = self.ledger()?;
        let mut out = Vec::new();
        for player in self.players()? {
            let p = player.id;
            let mut s = Score {
                player: p,
                outposts: 0,
                citadels: 0,
                causeways: 0,
                monuments: 0,
                awards: awards.values().filter(|&&h| h == p).count() as u32,
                wardens: wardens.get(&p).copied().unwrap_or(0),
                charters: 0,
                cards: ledger.hand(p).total(),
                longest_causeway: longest.get(&p).copied().unwrap_or(0),
            };
            for t in buildings.restrict(owned_by(p)).tuples() {
                match BuildingKind::parse(get_text(t, "kind")?) {
                    Some(BuildingKind::Outpost) => s.outposts = get_count(t, "pieces")?,
                    Some(BuildingKind::Citadel) => s.citadels = get_count(t, "pieces")?,
                    None => return Err(GameError::Corrupt("unknown building".to_string())),
                }
            }
            if let Some(t) = causeways.restrict(owned_by(p)).tuples().next() {
                s.causeways = get_count(t, "pieces")?;
            }
            for t in held.restrict(owned_by(p)).tuples() {
                s.charters += 1;
                if get_text(t, "kind")? == CharterKind::Monument.name() {
                    s.monuments += 1;
                }
            }
            out.push(s);
        }
        Ok(out)
    }

    /// The winner, once there is one.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn winner(&self) -> Result<Option<PlayerId>> {
        Ok(ints(&self.rel(n::WINNER)?, "player_id")?
            .first()
            .map(|&p| PlayerId(p)))
    }

    /// Who owes a discard, and how many cards.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn discards_due(&self) -> Result<BTreeMap<PlayerId, u32>> {
        self.rel(n::DISCARD_DUE)?
            .tuples()
            .map(|t| Ok((PlayerId(get_int(t, "player_id")?), get_count(t, "amount")?)))
            .collect()
    }

    /// The dice of the current turn, once rolled.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn dice(&self) -> Result<Option<(u32, u32)>> {
        self.rel(n::DICE)?
            .tuples()
            .next()
            .map(|t| Ok((get_count(t, "d1")?, get_count(t, "d2")?)))
            .transpose()
    }
}

/// The longest trail through `edges` (pairs of corners) using each edge at
/// most once and never continuing through a `blocked` corner.
///
/// A trail may begin or end at a blocked corner (an opponent's building
/// breaks a causeway only where it stands), but never pass through one.
#[must_use]
pub fn longest_trail(edges: &[(i64, i64)], blocked: &dyn Fn(i64) -> bool) -> u32 {
    fn walk(
        at: i64,
        edges: &[(i64, i64)],
        used: &mut Vec<bool>,
        blocked: &dyn Fn(i64) -> bool,
    ) -> u32 {
        let mut best = 0;
        for i in 0..edges.len() {
            if used[i] {
                continue;
            }
            let (a, b) = edges[i];
            let next = if a == at {
                b
            } else if b == at {
                a
            } else {
                continue;
            };
            used[i] = true;
            let onward = if blocked(next) {
                0
            } else {
                walk(next, edges, used, blocked)
            };
            used[i] = false;
            best = best.max(1 + onward);
        }
        best
    }
    let corners: BTreeSet<i64> = edges.iter().flat_map(|&e| <[i64; 2]>::from(e)).collect();
    let mut used = vec![false; edges.len()];
    corners
        .into_iter()
        // A trail may start at a blocked corner: `walk` stops on arriving at
        // one, so a blocked corner can only ever be an end of the trail,
        // never a corner it passes through.
        .map(|start| walk(start, edges, &mut used, blocked))
        .max()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trail_of_a_line() {
        let edges = [(1, 2), (2, 3), (3, 4)];
        assert_eq!(longest_trail(&edges, &|_| false), 3);
    }

    #[test]
    fn trail_broken_by_a_blocked_corner() {
        let edges = [(1, 2), (2, 3), (3, 4), (4, 5)];
        assert_eq!(longest_trail(&edges, &|v| v == 3), 2);
    }

    #[test]
    fn trail_of_a_fork_takes_the_longer_branches() {
        // 1-2-3-4 with a spur 2-5: the best trail is 3 long (5-2-3-4 or 1-2-3-4).
        let edges = [(1, 2), (2, 3), (3, 4), (2, 5)];
        assert_eq!(longest_trail(&edges, &|_| false), 3);
    }

    #[test]
    fn trail_round_a_loop() {
        // A hexagon of six edges is a closed trail of 6.
        let edges = [(1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 1)];
        assert_eq!(longest_trail(&edges, &|_| false), 6);
    }

    #[test]
    fn trail_between_two_blocked_ends_counts_every_segment() {
        // Opponents built at both ends (1 and 4), but nothing in the middle:
        // the causeway is unbroken and 3 long.
        let edges = [(1, 2), (2, 3), (3, 4)];
        assert_eq!(longest_trail(&edges, &|v| v == 1 || v == 4), 3);
    }

    #[test]
    fn trail_round_a_loop_through_a_blocked_corner() {
        // A hexagon with an opponent on corner 1: the trail may start and end
        // there, so all six segments still count.
        let edges = [(1, 2), (2, 3), (3, 4), (4, 5), (5, 6), (6, 1)];
        assert_eq!(longest_trail(&edges, &|v| v == 1), 6);
    }

    #[test]
    fn trail_of_nothing() {
        assert_eq!(longest_trail(&[], &|_| false), 0);
    }

    #[test]
    fn resource_names_parse_exactly() {
        assert_eq!(resource_named("salt").unwrap(), Resource::Salt);
        assert!(resource_named("sal").is_err());
    }
}
