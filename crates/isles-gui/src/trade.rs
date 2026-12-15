//! Offering another player a trade: what the player at the keyboard may
//! offer now, and the draft they build in the panel.
//!
//! The engine never lists [`Action::OfferTrade`] among the legal moves (the
//! variety of offers is unbounded), so the panel cannot take its controls
//! from [`isles::Game::legal_actions`] as it does for every other move.
//! Instead [`Trading`] is read from the relvars (the proposer's hand, the
//! other players' public card counts, the offers made this turn) and checks
//! a [`Draft`] with the engine's own rules, so the window can explain why an
//! offer cannot be sent before the engine has to refuse it. Whatever it lets
//! through still goes to [`isles::Game::apply`], which has the last word.

use isles::{Action, Bundle, PlayerId, Resource, cost};

/// Which side of an offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    /// What the proposer gives.
    Give,
    /// What the proposer asks for.
    Get,
}

/// An offer being built in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Draft {
    /// The player asked.
    pub with: PlayerId,
    /// What the proposer would give them.
    pub give: Bundle,
    /// What the proposer asks them for.
    pub get: Bundle,
}

impl Draft {
    /// An empty offer to `with`.
    #[must_use]
    pub const fn to(with: PlayerId) -> Self {
        Self {
            with,
            give: Bundle::EMPTY,
            get: Bundle::EMPTY,
        }
    }

    /// One side of the offer.
    #[must_use]
    pub const fn side(&self, side: Side) -> &Bundle {
        match side {
            Side::Give => &self.give,
            Side::Get => &self.get,
        }
    }

    /// One side of the offer, to change.
    pub const fn side_mut(&mut self, side: Side) -> &mut Bundle {
        match side {
            Side::Give => &mut self.give,
            Side::Get => &mut self.get,
        }
    }
}

/// What the player at the keyboard may offer now (they are the current
/// player in the main phase).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trading {
    /// The proposer.
    pub player: PlayerId,
    /// Their hand.
    pub hand: Bundle,
    /// The other players and how many cards each holds (public, as at a
    /// real table: what they hold stays hidden).
    pub partners: Vec<(PlayerId, u32)>,
    /// The offers made this turn.
    pub made: u32,
}

impl Trading {
    /// How many more offers may be made this turn.
    #[must_use]
    pub const fn left(&self) -> u32 {
        cost::OFFERS_PER_TURN.saturating_sub(self.made)
    }

    /// Why no offer may be made now, if none may.
    #[must_use]
    pub fn blocked(&self) -> Option<String> {
        if self.left() == 0 {
            return Some(format!(
                "You have made {} offers this turn, the most allowed.",
                self.made
            ));
        }
        if self.partners.is_empty() {
            return Some("There is nobody to trade with.".to_string());
        }
        if self.hand.is_empty() {
            return Some("You hold no cards to offer.".to_string());
        }
        None
    }

    /// A new draft, to the first other player, if an offer may be made.
    #[must_use]
    pub fn draft(&self) -> Option<Draft> {
        if self.blocked().is_some() {
            return None;
        }
        self.partners.first().map(|&(p, _)| Draft::to(p))
    }

    /// How many cards `p` holds, if they are a player to trade with.
    #[must_use]
    pub fn cards_of(&self, p: PlayerId) -> Option<u32> {
        self.partners
            .iter()
            .find(|(q, _)| *q == p)
            .map(|&(_, cards)| cards)
    }

    /// Whether `draft` may take one more `r` on `side`: the proposer gives
    /// only cards they hold, asks for no more cards than the other player
    /// holds, and no resource is on both sides.
    #[must_use]
    pub fn can_add(&self, draft: &Draft, side: Side, r: Resource) -> bool {
        match side {
            Side::Give => draft.get[r] == 0 && self.hand[r] > draft.give[r],
            Side::Get => {
                draft.give[r] == 0 && draft.get.total() < self.cards_of(draft.with).unwrap_or(0)
            }
        }
    }

    /// The move that sends `draft`, or why it cannot be sent yet.
    ///
    /// # Errors
    ///
    /// The reason, in words for the proposer.
    pub fn offer(&self, draft: &Draft) -> Result<Action, String> {
        if let Some(reason) = self.blocked() {
            return Err(reason);
        }
        let Some(cards) = self.cards_of(draft.with) else {
            return Err("Pick whom to offer the trade to.".to_string());
        };
        if draft.give.is_empty() {
            return Err("Pick what you give.".to_string());
        }
        if draft.get.is_empty() {
            return Err("Pick what you ask for.".to_string());
        }
        if Resource::ALL
            .iter()
            .any(|&r| draft.give[r] > 0 && draft.get[r] > 0)
        {
            return Err("A resource cannot be on both sides of a trade.".to_string());
        }
        if !self.hand.covers(&draft.give) {
            return Err("You do not hold what you offer.".to_string());
        }
        if draft.get.total() > cards {
            return Err(format!(
                "They hold only {cards} card{}.",
                if cards == 1 { "" } else { "s" }
            ));
        }
        Ok(Action::OfferTrade {
            with: draft.with,
            give: draft.give,
            get: draft.get,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Resource::{Clay, Copper, Grain, Salt, Timber};

    const ME: PlayerId = PlayerId(0);
    const ROOK: PlayerId = PlayerId(1);
    const WREN: PlayerId = PlayerId(2);

    fn trading() -> Trading {
        Trading {
            player: ME,
            hand: Bundle::from_pairs(&[(Clay, 2), (Salt, 1)]),
            partners: vec![(ROOK, 3), (WREN, 0)],
            made: 0,
        }
    }

    #[test]
    fn a_draft_starts_empty_with_the_first_other_player() {
        let t = trading();
        let d = t.draft().unwrap();
        assert_eq!(d, Draft::to(ROOK));
        assert_eq!(*d.side(Side::Give), Bundle::EMPTY);
        assert_eq!(*d.side(Side::Get), Bundle::EMPTY);
        assert_eq!(t.left(), 3);
        assert_eq!(t.blocked(), None);
        assert_eq!(t.cards_of(WREN), Some(0));
        assert_eq!(t.cards_of(ME), None, "nobody trades with themselves");
    }

    #[test]
    fn only_held_cards_are_given_and_no_more_asked_than_they_hold() {
        let t = trading();
        let mut d = t.draft().unwrap();
        assert!(t.can_add(&d, Side::Give, Clay));
        assert!(!t.can_add(&d, Side::Give, Grain), "no grain held");
        d.side_mut(Side::Give)[Clay] = 2;
        assert!(!t.can_add(&d, Side::Give, Clay), "both clay given");
        assert!(!t.can_add(&d, Side::Get, Clay), "clay is on the give side");
        for _ in 0..3 {
            assert!(t.can_add(&d, Side::Get, Grain));
            d.side_mut(Side::Get)[Grain] += 1;
        }
        assert!(!t.can_add(&d, Side::Get, Timber), "Rook holds only 3 cards");
        assert!(!t.can_add(&d, Side::Give, Grain), "grain is asked for");
        let wren = Draft::to(WREN);
        assert!(!t.can_add(&wren, Side::Get, Copper), "Wren holds nothing");
    }

    #[test]
    fn a_finished_draft_becomes_the_offer_move() {
        let t = trading();
        let mut d = t.draft().unwrap();
        assert_eq!(t.offer(&d), Err("Pick what you give.".to_string()));
        d.give[Clay] = 1;
        assert_eq!(t.offer(&d), Err("Pick what you ask for.".to_string()));
        d.get[Grain] = 2;
        assert_eq!(
            t.offer(&d),
            Ok(Action::OfferTrade {
                with: ROOK,
                give: Bundle::of(Clay, 1),
                get: Bundle::of(Grain, 2),
            })
        );
    }

    #[test]
    fn drafts_the_rules_refuse_are_explained() {
        let t = trading();
        let mut both = Draft::to(ROOK);
        both.give[Clay] = 1;
        both.get[Clay] = 1;
        assert!(t.offer(&both).unwrap_err().contains("both sides"));
        let mut too_much = Draft::to(ROOK);
        too_much.give[Salt] = 2;
        too_much.get[Grain] = 1;
        assert!(t.offer(&too_much).unwrap_err().contains("do not hold"));
        let mut greedy = Draft::to(ROOK);
        greedy.give[Salt] = 1;
        greedy.get[Grain] = 4;
        assert_eq!(t.offer(&greedy), Err("They hold only 3 cards.".to_string()));
        let mut from_wren = Draft::to(WREN);
        from_wren.give[Salt] = 1;
        from_wren.get[Grain] = 1;
        assert_eq!(
            t.offer(&from_wren),
            Err("They hold only 0 cards.".to_string())
        );
        let mut one = Trading {
            partners: vec![(ROOK, 1)],
            ..trading()
        };
        greedy.get[Grain] = 2;
        assert_eq!(
            one.offer(&greedy),
            Err("They hold only 1 card.".to_string())
        );
        one.partners.clear();
        assert_eq!(
            one.offer(&greedy),
            Err("There is nobody to trade with.".to_string())
        );
        let stranger = Draft {
            with: PlayerId(7),
            ..greedy
        };
        assert_eq!(
            t.offer(&stranger),
            Err("Pick whom to offer the trade to.".to_string())
        );
    }

    #[test]
    fn no_offer_once_three_are_made_or_with_an_empty_hand() {
        let capped = Trading {
            made: cost::OFFERS_PER_TURN,
            ..trading()
        };
        assert_eq!(capped.left(), 0);
        assert_eq!(
            capped.blocked().as_deref(),
            Some("You have made 3 offers this turn, the most allowed.")
        );
        assert_eq!(capped.draft(), None);
        let mut d = Draft::to(ROOK);
        d.give[Clay] = 1;
        d.get[Grain] = 1;
        assert!(capped.offer(&d).unwrap_err().contains("3 offers"));
        let broke = Trading {
            hand: Bundle::EMPTY,
            ..trading()
        };
        assert_eq!(
            broke.blocked().as_deref(),
            Some("You hold no cards to offer.")
        );
        let alone = Trading {
            partners: Vec::new(),
            ..trading()
        };
        assert_eq!(alone.draft(), None);
    }
}
