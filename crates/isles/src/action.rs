//! What players can do, the phases of a turn, and what happens as a result.

use core::fmt;

use crate::domain::{
    Award, BuildingKind, Bundle, CharterKind, EdgeId, PlayerId, Resource, TileId, VertexId,
};

/// Where the game is in its turn structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Setup: the seat in turn places a free outpost.
    SetupOutpost,
    /// Setup: the seat in turn places a free causeway touching that outpost.
    SetupCauseway,
    /// A turn begins: roll the dice (a charter may be played first).
    Roll,
    /// A 7 was rolled: players holding more than 7 cards discard half.
    Discard,
    /// The current player moves the storm and may raid a neighbour.
    MoveStorm,
    /// Build, trade and play charters, then end the turn.
    Main,
    /// A surveyor was played: place free causeways.
    FreeCauseways,
    /// The current player has offered a trade: the other player accepts or
    /// declines it (see `OFFER` in `docs/schema.md`).
    Offer,
    /// Someone has won.
    Over,
}

impl Phase {
    /// Every phase.
    pub const ALL: [Self; 9] = [
        Self::SetupOutpost,
        Self::SetupCauseway,
        Self::Roll,
        Self::Discard,
        Self::MoveStorm,
        Self::Main,
        Self::FreeCauseways,
        Self::Offer,
        Self::Over,
    ];

    /// The name stored in the `GAME` relvar.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::SetupOutpost => "setup outpost",
            Self::SetupCauseway => "setup causeway",
            Self::Roll => "roll",
            Self::Discard => "discard",
            Self::MoveStorm => "move storm",
            Self::Main => "main",
            Self::FreeCauseways => "free causeways",
            Self::Offer => "offer",
            Self::Over => "over",
        }
    }

    /// Parses a stored name.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.name() == text)
    }
}

impl fmt::Display for Phase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A move.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Action {
    /// Place an outpost: free during setup, otherwise it costs [`crate::cost::OUTPOST`].
    BuildOutpost(VertexId),
    /// Place a causeway: free during setup and after a surveyor, otherwise
    /// it costs [`crate::cost::CAUSEWAY`].
    BuildCauseway(EdgeId),
    /// Upgrade one of your outposts.
    BuildCitadel(VertexId),
    /// Buy the top charter of the deck.
    BuyCharter,
    /// Play a warden: then move the storm.
    PlayWarden,
    /// Play a surveyor: then place up to two free causeways.
    PlaySurveyor,
    /// Play a bounty: take these two resources from the bank.
    PlayBounty(Resource, Resource),
    /// Play a decree: every other player gives you all of this resource.
    PlayDecree(Resource),
    /// Roll the dice.
    Roll,
    /// Give these cards back to the bank (when you owe a discard).
    Discard(Bundle),
    /// Move the storm to a hex and raid a player with a building on it.
    MoveStorm {
        /// Where the storm goes.
        tile: TileId,
        /// Whom to raid; required when someone there has cards.
        victim: Option<PlayerId>,
    },
    /// Trade with the bank at your best rate for `give`, receiving one `get`.
    BankTrade {
        /// What you hand over (2, 3 or 4 of it).
        give: Resource,
        /// What you receive (one).
        get: Resource,
    },
    /// Offer another player a trade (current player, main phase). The game
    /// moves to [`Phase::Offer`] and waits for `with` to answer with
    /// [`Action::AcceptTrade`] or [`Action::DeclineTrade`]. At most
    /// [`crate::cost::OFFERS_PER_TURN`] offers may be made each turn.
    ///
    /// The variety of offers is unbounded, so [`crate::Game::legal_actions`]
    /// never lists this move; it is always worth trying in the main phase.
    OfferTrade {
        /// The player asked.
        with: PlayerId,
        /// What you would give them.
        give: Bundle,
        /// What they would give you.
        get: Bundle,
    },
    /// Accept the pending offer (the player it was made to): both sides
    /// change hands and play returns to the main phase.
    AcceptTrade,
    /// Decline the pending offer (the player it was made to): nothing
    /// changes hands and play returns to the main phase.
    DeclineTrade,
    /// Pass play to the next seat.
    EndTurn,
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BuildOutpost(v) => write!(f, "build an outpost at corner {v}"),
            Self::BuildCauseway(e) => write!(f, "build a causeway on side {e}"),
            Self::BuildCitadel(v) => write!(f, "upgrade the outpost at corner {v}"),
            Self::BuyCharter => f.write_str("buy a charter"),
            Self::PlayWarden => f.write_str("play a warden"),
            Self::PlaySurveyor => f.write_str("play a surveyor"),
            Self::PlayBounty(a, b) => write!(f, "play a bounty for {a} and {b}"),
            Self::PlayDecree(r) => write!(f, "play a decree on {r}"),
            Self::Roll => f.write_str("roll the dice"),
            Self::Discard(b) => write!(f, "discard {b}"),
            Self::MoveStorm { tile, victim } => match victim {
                Some(p) => write!(f, "move the storm to hex {tile} and raid player {p}"),
                None => write!(f, "move the storm to hex {tile}"),
            },
            Self::BankTrade { give, get } => write!(f, "trade {give} for {get} with the bank"),
            Self::OfferTrade { with, give, get } => {
                write!(f, "offer player {with} {give} for {get}")
            }
            Self::AcceptTrade => f.write_str("accept the offer"),
            Self::DeclineTrade => f.write_str("decline the offer"),
            Self::EndTurn => f.write_str("end the turn"),
        }
    }
}

/// Something that happened, for the interface to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A piece was placed.
    Built {
        /// Who built.
        player: PlayerId,
        /// What.
        kind: Piece,
    },
    /// Setup resources were handed out.
    StartingResources {
        /// Who received them.
        player: PlayerId,
        /// What.
        bundle: Bundle,
    },
    /// The dice were rolled.
    Rolled {
        /// Who rolled.
        player: PlayerId,
        /// First die.
        d1: u32,
        /// Second die.
        d2: u32,
    },
    /// Hexes produced for a player.
    Produced {
        /// Who received.
        player: PlayerId,
        /// What.
        bundle: Bundle,
    },
    /// The bank ran short of a resource and paid nobody for it.
    Shortage(Resource),
    /// Players must discard.
    MustDiscard(Vec<(PlayerId, u32)>),
    /// A player discarded.
    Discarded {
        /// Who.
        player: PlayerId,
        /// What.
        bundle: Bundle,
    },
    /// The storm moved.
    StormMoved(TileId),
    /// A player raided another.
    Raided {
        /// The raider.
        thief: PlayerId,
        /// The victim.
        victim: PlayerId,
        /// The card taken.
        resource: Resource,
    },
    /// A charter was bought.
    CharterBought {
        /// Who.
        player: PlayerId,
        /// What it is (only its holder should be shown this).
        kind: CharterKind,
    },
    /// A charter was played.
    CharterPlayed {
        /// Who.
        player: PlayerId,
        /// What.
        kind: CharterKind,
    },
    /// Cards changed hands outside production (trades, bounties, decrees).
    Transferred {
        /// Who received.
        to: Option<PlayerId>,
        /// Who gave (`None` is the bank).
        from: Option<PlayerId>,
        /// What.
        bundle: Bundle,
    },
    /// A trade was offered (public, as at a real table).
    Offered {
        /// Who offers.
        proposer: PlayerId,
        /// Who is asked.
        responder: PlayerId,
        /// What the proposer would give.
        give: Bundle,
        /// What the proposer asks for.
        get: Bundle,
    },
    /// The pending offer was accepted (the cards follow as
    /// [`Event::Transferred`]).
    OfferAccepted {
        /// Who made the offer.
        proposer: PlayerId,
        /// Who accepted it.
        responder: PlayerId,
    },
    /// The pending offer was declined.
    OfferDeclined {
        /// Who made the offer.
        proposer: PlayerId,
        /// Who declined it.
        responder: PlayerId,
    },
    /// An award changed hands.
    AwardChanged {
        /// Which.
        award: Award,
        /// The new holder, if anyone.
        holder: Option<PlayerId>,
    },
    /// The turn passed.
    TurnBegan {
        /// The new current player.
        player: PlayerId,
        /// The turn number.
        turn: u32,
    },
    /// Someone won.
    Won(PlayerId),
}

/// A piece on the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    /// A building at a corner.
    Building(BuildingKind, VertexId),
    /// A causeway on a side.
    Causeway(EdgeId),
}

fn who(p: Option<PlayerId>) -> String {
    p.map_or_else(|| "the bank".to_string(), |p| format!("player {p}"))
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Built { player, kind } => match kind {
                Piece::Building(k, v) => {
                    let article = if *k == BuildingKind::Outpost {
                        "an"
                    } else {
                        "a"
                    };
                    write!(f, "player {player} built {article} {k} at corner {v}")
                }
                Piece::Causeway(e) => write!(f, "player {player} built a causeway on side {e}"),
            },
            Self::StartingResources { player, bundle } => {
                write!(f, "player {player} starts with {bundle}")
            }
            Self::Rolled { player, d1, d2 } => {
                write!(f, "player {player} rolled {d1} + {d2} = {}", d1 + d2)
            }
            Self::Produced { player, bundle } => write!(f, "player {player} collects {bundle}"),
            Self::Shortage(r) => write!(f, "the bank is short of {r}: nobody collects it"),
            Self::MustDiscard(list) => {
                let parts: Vec<String> = list
                    .iter()
                    .map(|(p, n)| format!("player {p} discards {n}"))
                    .collect();
                write!(f, "a 7! {}", parts.join(", "))
            }
            Self::Discarded { player, bundle } => write!(f, "player {player} discarded {bundle}"),
            Self::StormMoved(t) => write!(f, "the storm moves to hex {t}"),
            Self::Raided { thief, victim, .. } => {
                write!(f, "player {thief} raided a card from player {victim}")
            }
            Self::CharterBought { player, .. } => write!(f, "player {player} bought a charter"),
            Self::CharterPlayed { player, kind } => write!(f, "player {player} played a {kind}"),
            Self::Transferred { to, from, bundle } => {
                write!(f, "{} gave {} {bundle}", who(*from), who(*to))
            }
            Self::Offered {
                proposer,
                responder,
                give,
                get,
            } => write!(
                f,
                "player {proposer} offers player {responder} {give} for {get}"
            ),
            Self::OfferAccepted {
                proposer,
                responder,
            } => write!(f, "player {responder} accepts player {proposer}'s offer"),
            Self::OfferDeclined {
                proposer,
                responder,
            } => write!(f, "player {responder} declines player {proposer}'s offer"),
            Self::AwardChanged { award, holder } => match holder {
                Some(p) => write!(f, "player {p} now holds the {award}"),
                None => write!(f, "nobody holds the {award}"),
            },
            Self::TurnBegan { player, turn } => write!(f, "turn {turn}: player {player} to play"),
            Self::Won(p) => write!(f, "player {p} wins!"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_names_round_trip() {
        for p in Phase::ALL {
            assert_eq!(Phase::parse(p.name()), Some(p));
        }
        assert_eq!(Phase::parse("lunch"), None);
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one line per variant
    fn actions_and_events_describe_themselves() {
        let actions = [
            Action::BuildOutpost(VertexId(3)),
            Action::BuildCauseway(EdgeId(4)),
            Action::BuildCitadel(VertexId(3)),
            Action::BuyCharter,
            Action::PlayWarden,
            Action::PlaySurveyor,
            Action::PlayBounty(Resource::Clay, Resource::Salt),
            Action::PlayDecree(Resource::Grain),
            Action::Roll,
            Action::Discard(Bundle::of(Resource::Timber, 2)),
            Action::MoveStorm {
                tile: TileId(1),
                victim: Some(PlayerId(2)),
            },
            Action::MoveStorm {
                tile: TileId(1),
                victim: None,
            },
            Action::BankTrade {
                give: Resource::Clay,
                get: Resource::Copper,
            },
            Action::OfferTrade {
                with: PlayerId(1),
                give: Bundle::of(Resource::Clay, 1),
                get: Bundle::of(Resource::Grain, 1),
            },
            Action::AcceptTrade,
            Action::DeclineTrade,
            Action::EndTurn,
        ];
        for a in actions {
            assert_ne!(a.to_string(), "");
        }
        let p = PlayerId(0);
        let events = [
            Event::Built {
                player: p,
                kind: Piece::Causeway(EdgeId(1)),
            },
            Event::Built {
                player: p,
                kind: Piece::Building(BuildingKind::Outpost, VertexId(1)),
            },
            Event::StartingResources {
                player: p,
                bundle: Bundle::EMPTY,
            },
            Event::Rolled {
                player: p,
                d1: 3,
                d2: 4,
            },
            Event::Produced {
                player: p,
                bundle: Bundle::of(Resource::Salt, 1),
            },
            Event::Shortage(Resource::Salt),
            Event::MustDiscard(vec![(p, 4)]),
            Event::Discarded {
                player: p,
                bundle: Bundle::EMPTY,
            },
            Event::StormMoved(TileId(2)),
            Event::Raided {
                thief: p,
                victim: PlayerId(1),
                resource: Resource::Clay,
            },
            Event::CharterBought {
                player: p,
                kind: CharterKind::Warden,
            },
            Event::CharterPlayed {
                player: p,
                kind: CharterKind::Warden,
            },
            Event::Transferred {
                to: Some(p),
                from: None,
                bundle: Bundle::EMPTY,
            },
            Event::AwardChanged {
                award: Award::GrandCauseway,
                holder: None,
            },
            Event::AwardChanged {
                award: Award::WardensBanner,
                holder: Some(p),
            },
            Event::Offered {
                proposer: p,
                responder: PlayerId(1),
                give: Bundle::of(Resource::Clay, 1),
                get: Bundle::of(Resource::Grain, 2),
            },
            Event::OfferAccepted {
                proposer: p,
                responder: PlayerId(1),
            },
            Event::OfferDeclined {
                proposer: p,
                responder: PlayerId(1),
            },
            Event::TurnBegan { player: p, turn: 3 },
            Event::Won(p),
        ];
        assert_eq!(events[3].to_string(), "player 0 rolled 3 + 4 = 7");
        assert_eq!(
            events[1].to_string(),
            "player 0 built an outpost at corner 1"
        );
        assert_eq!(
            Event::Built {
                player: p,
                kind: Piece::Building(BuildingKind::Citadel, VertexId(1))
            }
            .to_string(),
            "player 0 built a citadel at corner 1"
        );
        for e in events {
            assert_ne!(e.to_string(), "");
        }
    }

    #[test]
    fn offers_read_as_at_a_table() {
        let (p, q) = (PlayerId(0), PlayerId(1));
        assert_eq!(
            Event::Offered {
                proposer: p,
                responder: q,
                give: Bundle::of(Resource::Clay, 1),
                get: Bundle::of(Resource::Grain, 2),
            }
            .to_string(),
            "player 0 offers player 1 1 clay for 2 grain"
        );
        assert_eq!(
            Event::OfferAccepted {
                proposer: p,
                responder: q
            }
            .to_string(),
            "player 1 accepts player 0's offer"
        );
        assert_eq!(
            Event::OfferDeclined {
                proposer: p,
                responder: q
            }
            .to_string(),
            "player 1 declines player 0's offer"
        );
        assert_eq!(Phase::parse("offer"), Some(Phase::Offer));
    }
}
