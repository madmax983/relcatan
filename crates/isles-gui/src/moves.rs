//! The legal moves of the player at the keyboard, sorted into what the
//! window offers: spots on the board to click and buttons in the panel.
//!
//! Every button and highlighted spot comes from [`isles::Game::legal_actions`],
//! so whatever the window lets a player do is a move the engine accepts.
//! A move the window has no dedicated control for is kept in
//! [`Moves::other`] and offered as a plain button, so a player is never
//! left without a way to move.

use std::collections::{BTreeMap, BTreeSet};

use isles::{Action, Bundle, PlayerId, Resource, TileId, VertexId};

use crate::geometry::{Clickable, Spot};

/// What a click on the board builds in the main phase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuildMode {
    /// Causeways on sides.
    Causeway,
    /// Outposts on corners.
    Outpost,
    /// Citadels on the player's own outposts.
    Citadel,
}

impl BuildMode {
    /// Every mode, in the order the panel shows them.
    pub const ALL: [Self; 3] = [Self::Causeway, Self::Outpost, Self::Citadel];

    /// The piece's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Causeway => "causeway",
            Self::Outpost => "outpost",
            Self::Citadel => "citadel",
        }
    }

    /// What the piece costs.
    #[must_use]
    pub const fn cost(self) -> Bundle {
        match self {
            Self::Causeway => isles::cost::CAUSEWAY,
            Self::Outpost => isles::cost::OUTPOST,
            Self::Citadel => isles::cost::CITADEL,
        }
    }
}

/// The legal moves, sorted by the control that offers them.
// Each flag is a separate legal move with its own button, not a state.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Moves {
    /// Corners for an outpost.
    pub outposts: BTreeSet<VertexId>,
    /// Outposts that can become citadels.
    pub citadels: BTreeSet<VertexId>,
    /// Sides for a causeway.
    pub causeways: BTreeSet<isles::EdgeId>,
    /// Where the storm may go, and whom it may then raid there (`None`
    /// when nobody there can be raided).
    pub storm: BTreeMap<TileId, Vec<Option<PlayerId>>>,
    /// Rolling the dice.
    pub roll: bool,
    /// Ending the turn.
    pub end_turn: bool,
    /// Buying a charter.
    pub buy_charter: bool,
    /// Playing a warden.
    pub warden: bool,
    /// Playing a surveyor.
    pub surveyor: bool,
    /// The bounties that may be played (pairs in canonical order).
    pub bounties: BTreeSet<(Resource, Resource)>,
    /// The resources a decree may name.
    pub decrees: BTreeSet<Resource>,
    /// Bank trades: what is given, what is received.
    pub bank: BTreeSet<(Resource, Resource)>,
    /// The discards that may be made.
    pub discards: BTreeSet<Bundle>,
    /// Accepting the pending trade offer (only if the player can pay).
    pub accept: bool,
    /// Declining the pending trade offer.
    pub decline: bool,
    /// Moves with no control of their own, in the engine's order.
    pub other: Vec<Action>,
}

impl Moves {
    /// Sorts `actions` (one player's legal moves).
    #[must_use]
    pub fn sort(actions: &[Action]) -> Self {
        let mut moves = Self::default();
        for action in actions {
            match action {
                Action::BuildOutpost(v) => {
                    moves.outposts.insert(*v);
                }
                Action::BuildCitadel(v) => {
                    moves.citadels.insert(*v);
                }
                Action::BuildCauseway(e) => {
                    moves.causeways.insert(*e);
                }
                Action::MoveStorm { tile, victim } => {
                    moves.storm.entry(*tile).or_default().push(*victim);
                }
                Action::Roll => moves.roll = true,
                Action::EndTurn => moves.end_turn = true,
                Action::BuyCharter => moves.buy_charter = true,
                Action::PlayWarden => moves.warden = true,
                Action::PlaySurveyor => moves.surveyor = true,
                Action::PlayBounty(a, b) => {
                    moves.bounties.insert(ordered(*a, *b));
                }
                Action::PlayDecree(r) => {
                    moves.decrees.insert(*r);
                }
                Action::BankTrade { give, get } => {
                    moves.bank.insert((*give, *get));
                }
                Action::Discard(b) => {
                    moves.discards.insert(*b);
                }
                Action::AcceptTrade => moves.accept = true,
                Action::DeclineTrade => moves.decline = true,
                other @ Action::OfferTrade { .. } => moves.other.push(other.clone()),
            }
        }
        moves
    }

    /// Whether `mode` has anywhere to build.
    #[must_use]
    pub fn can_build(&self, mode: BuildMode) -> bool {
        match mode {
            BuildMode::Causeway => !self.causeways.is_empty(),
            BuildMode::Outpost => !self.outposts.is_empty(),
            BuildMode::Citadel => !self.citadels.is_empty(),
        }
    }

    /// The spots to highlight. In the main phase (`main`) only the chosen
    /// build `mode`'s spots are offered, so a stray click never spends
    /// cards; in every other phase the board is the only way to move, so
    /// every legal spot is offered.
    #[must_use]
    pub fn clickable(&self, main: bool, mode: Option<BuildMode>) -> Clickable {
        let wanted = |m: BuildMode| if main { mode == Some(m) } else { true };
        Clickable {
            corners: if wanted(BuildMode::Outpost) {
                self.outposts.clone()
            } else {
                BTreeSet::new()
            }
            .into_iter()
            .chain(if wanted(BuildMode::Citadel) {
                self.citadels.clone()
            } else {
                BTreeSet::new()
            })
            .collect(),
            sides: if wanted(BuildMode::Causeway) {
                self.causeways.clone()
            } else {
                BTreeSet::new()
            },
            hexes: self.storm.keys().copied().collect(),
        }
    }

    /// What a click on `spot` does.
    #[must_use]
    pub fn choose(&self, spot: Spot) -> Option<Choice> {
        match spot {
            Spot::Corner(v) if self.outposts.contains(&v) => {
                Some(Choice::Play(Action::BuildOutpost(v)))
            }
            Spot::Corner(v) if self.citadels.contains(&v) => {
                Some(Choice::Play(Action::BuildCitadel(v)))
            }
            Spot::Side(e) if self.causeways.contains(&e) => {
                Some(Choice::Play(Action::BuildCauseway(e)))
            }
            Spot::Hex(tile) => {
                let victims = self.storm.get(&tile)?;
                match victims.as_slice() {
                    [victim] => Some(Choice::Play(Action::MoveStorm {
                        tile,
                        victim: *victim,
                    })),
                    several => Some(Choice::PickVictim(
                        tile,
                        several.iter().filter_map(|v| *v).collect(),
                    )),
                }
            }
            Spot::Corner(_) | Spot::Side(_) => None,
        }
    }

    /// The bounty for `picked`, if exactly two resources are picked and the
    /// bank can pay them.
    #[must_use]
    pub fn bounty(&self, picked: &[Resource]) -> Option<Action> {
        match picked {
            [a, b] => {
                let (a, b) = ordered(*a, *b);
                self.bounties
                    .contains(&(a, b))
                    .then_some(Action::PlayBounty(a, b))
            }
            _ => None,
        }
    }

    /// Whether a bounty may pick `r` next, after `picked`: the bank must
    /// hold enough for some bounty containing everything picked so far.
    #[must_use]
    pub fn bounty_allows(&self, picked: &[Resource], r: Resource) -> bool {
        let mut with: Vec<Resource> = picked.to_vec();
        with.push(r);
        match with.as_slice() {
            [x] => self.bounties.iter().any(|&(a, b)| a == *x || b == *x),
            [_, _] => self.bounty(&with).is_some(),
            _ => false,
        }
    }

    /// The resources the bank may be offered (each paired with something
    /// it can give back).
    #[must_use]
    pub fn bank_gives(&self) -> BTreeSet<Resource> {
        self.bank.iter().map(|&(give, _)| give).collect()
    }

    /// Whether the discard picked so far, `picked`, can grow by one `r`
    /// towards a legal discard.
    #[must_use]
    pub fn discard_allows(&self, picked: &Bundle, r: Resource) -> bool {
        let mut next = *picked;
        next[r] += 1;
        self.discards.iter().any(|d| d.covers(&next))
    }

    /// How many cards a discard must hold (0 when none is owed).
    #[must_use]
    pub fn discard_size(&self) -> u32 {
        self.discards.iter().next().map_or(0, Bundle::total)
    }
}

/// What a click on a board spot asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    /// Make this move.
    Play(Action),
    /// The storm may go to this hex, but the player must pick whom to raid.
    PickVictim(TileId, Vec<PlayerId>),
}

/// `(a, b)` in canonical order.
fn ordered(a: Resource, b: Resource) -> (Resource, Resource) {
    if a <= b { (a, b) } else { (b, a) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use isles::{EdgeId, PlayerId};

    fn sample() -> Moves {
        Moves::sort(&[
            Action::BuildOutpost(VertexId(3)),
            Action::BuildCitadel(VertexId(9)),
            Action::BuildCauseway(EdgeId(4)),
            Action::MoveStorm {
                tile: TileId(1),
                victim: None,
            },
            Action::MoveStorm {
                tile: TileId(2),
                victim: Some(PlayerId(1)),
            },
            Action::MoveStorm {
                tile: TileId(3),
                victim: Some(PlayerId(1)),
            },
            Action::MoveStorm {
                tile: TileId(3),
                victim: Some(PlayerId(2)),
            },
            Action::Roll,
            Action::EndTurn,
            Action::BuyCharter,
            Action::PlayWarden,
            Action::PlaySurveyor,
            Action::PlayBounty(Resource::Salt, Resource::Clay),
            Action::PlayBounty(Resource::Grain, Resource::Grain),
            Action::PlayDecree(Resource::Copper),
            Action::BankTrade {
                give: Resource::Clay,
                get: Resource::Grain,
            },
            Action::Discard(Bundle::from_pairs(&[
                (Resource::Clay, 1),
                (Resource::Salt, 1),
            ])),
            Action::Discard(Bundle::of(Resource::Clay, 2)),
            Action::AcceptTrade,
            Action::DeclineTrade,
        ])
    }

    #[test]
    fn every_move_lands_in_its_control() {
        let m = sample();
        assert!(m.roll && m.end_turn && m.buy_charter && m.warden && m.surveyor);
        assert!(m.accept && m.decline);
        assert_eq!(m.outposts.len(), 1);
        assert_eq!(m.citadels.len(), 1);
        assert_eq!(m.causeways.len(), 1);
        assert_eq!(m.storm.len(), 3);
        assert!(m.bounties.contains(&(Resource::Clay, Resource::Salt)));
        assert!(m.decrees.contains(&Resource::Copper));
        assert_eq!(m.bank_gives(), BTreeSet::from([Resource::Clay]));
        assert_eq!(m.discard_size(), 2);
        assert_eq!(m.other, []);
        assert_eq!(Moves::default().discard_size(), 0);
        let unknown = Action::OfferTrade {
            with: PlayerId(1),
            give: Bundle::of(Resource::Clay, 1),
            get: Bundle::of(Resource::Salt, 1),
        };
        assert_eq!(
            Moves::sort(std::slice::from_ref(&unknown)).other,
            [unknown],
            "a move with no control of its own is kept"
        );
    }

    #[test]
    fn the_main_phase_highlights_only_the_chosen_piece() {
        let m = sample();
        assert!(
            m.clickable(true, None).corners.is_empty() && m.clickable(true, None).sides.is_empty()
        );
        let outposts = m.clickable(true, Some(BuildMode::Outpost));
        assert_eq!(outposts.corners, BTreeSet::from([VertexId(3)]));
        assert!(outposts.sides.is_empty());
        let citadels = m.clickable(true, Some(BuildMode::Citadel));
        assert_eq!(citadels.corners, BTreeSet::from([VertexId(9)]));
        let causeways = m.clickable(true, Some(BuildMode::Causeway));
        assert_eq!(causeways.sides, BTreeSet::from([EdgeId(4)]));
        let setup = m.clickable(false, None);
        assert_eq!(setup.len(), 2 + 1 + 3);
        for mode in BuildMode::ALL {
            assert!(m.can_build(mode));
            assert!(!Moves::default().can_build(mode));
            assert_ne!(mode.name(), "");
            assert!(mode.cost().total() >= 2);
        }
    }

    #[test]
    fn clicks_choose_the_listed_move() {
        let m = sample();
        assert_eq!(
            m.choose(Spot::Corner(VertexId(3))),
            Some(Choice::Play(Action::BuildOutpost(VertexId(3))))
        );
        assert_eq!(
            m.choose(Spot::Corner(VertexId(9))),
            Some(Choice::Play(Action::BuildCitadel(VertexId(9))))
        );
        assert_eq!(
            m.choose(Spot::Side(EdgeId(4))),
            Some(Choice::Play(Action::BuildCauseway(EdgeId(4))))
        );
        assert_eq!(m.choose(Spot::Corner(VertexId(4))), None);
        assert_eq!(m.choose(Spot::Side(EdgeId(5))), None);
        assert_eq!(m.choose(Spot::Hex(TileId(7))), None);
    }

    #[test]
    fn the_storm_raids_the_only_victim_and_asks_when_there_are_several() {
        let m = sample();
        assert_eq!(
            m.choose(Spot::Hex(TileId(1))),
            Some(Choice::Play(Action::MoveStorm {
                tile: TileId(1),
                victim: None
            }))
        );
        assert_eq!(
            m.choose(Spot::Hex(TileId(2))),
            Some(Choice::Play(Action::MoveStorm {
                tile: TileId(2),
                victim: Some(PlayerId(1))
            }))
        );
        assert_eq!(
            m.choose(Spot::Hex(TileId(3))),
            Some(Choice::PickVictim(
                TileId(3),
                vec![PlayerId(1), PlayerId(2)]
            ))
        );
    }

    #[test]
    fn bounties_take_two_resources_in_either_order() {
        let m = sample();
        assert_eq!(
            m.bounty(&[Resource::Salt, Resource::Clay]),
            Some(Action::PlayBounty(Resource::Clay, Resource::Salt))
        );
        assert_eq!(m.bounty(&[Resource::Salt]), None);
        assert_eq!(m.bounty(&[Resource::Salt, Resource::Salt]), None);
        assert!(m.bounty_allows(&[], Resource::Grain));
        assert!(m.bounty_allows(&[Resource::Grain], Resource::Grain));
        assert!(!m.bounty_allows(&[Resource::Grain], Resource::Clay));
        assert!(!m.bounty_allows(&[], Resource::Timber));
        assert!(!m.bounty_allows(&[Resource::Clay, Resource::Salt], Resource::Clay));
    }

    #[test]
    fn a_discard_grows_only_towards_a_legal_one() {
        let m = sample();
        let mut picked = Bundle::EMPTY;
        assert!(m.discard_allows(&picked, Resource::Clay));
        assert!(!m.discard_allows(&picked, Resource::Timber));
        picked[Resource::Clay] = 2;
        assert!(!m.discard_allows(&picked, Resource::Salt));
        assert!(!m.discard_allows(&picked, Resource::Clay));
    }
}
