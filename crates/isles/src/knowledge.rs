//! What the whole table knows about each hand (ADR 0007).
//!
//! Every card that moves in Tuple Isles moves in public with its resource
//! named (production, building, bank trades, discards, charters, accepted
//! offers), except one: a storm raid shows *that* a card changed hands, not
//! which. Anyone watching can therefore keep, for each player and resource,
//! an interval `[low, high]` that always contains the real amount. The
//! engine keeps it for them in the `KNOWN` relvar, updated by the
//! [proved kernel functions](crate::kernel) in the same statement that
//! moves the cards, and the database refuses any state in which a hand lies
//! outside its interval (the `knowledge_is_sound` assertion).
//!
//! [`Knowledge`] is public information: any interface may show it to
//! anyone, and the bot chooses its trade partners with it instead of
//! reading their hands.

use crate::domain::{Bundle, Resource};
use crate::kernel;

/// What the table can deduce about one player's hand: for every resource,
/// the hand holds at least `low` and at most `high` cards of it.
///
/// It is built only from public moves (and the public card count of the
/// hand), so showing it reveals nothing that a careful observer did not
/// already know.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Knowledge {
    /// Cards of each resource the hand surely holds.
    pub low: Bundle,
    /// Cards of each resource the hand may hold, at most.
    pub high: Bundle,
}

impl Knowledge {
    /// Knowledge of a hand that is known card for card.
    #[must_use]
    pub const fn exact(hand: Bundle) -> Self {
        Self {
            low: hand,
            high: hand,
        }
    }

    /// All the table knows of a hand of `total` cards when it has seen none
    /// of them: anything from none to all of them of each resource.
    #[must_use]
    pub const fn vague(total: u32) -> Self {
        Self {
            low: Bundle::EMPTY,
            high: Bundle([total; 5]),
        }
    }

    /// Whether `hand` fits these bounds (the database asserts that every
    /// real hand does).
    #[must_use]
    pub fn contains(&self, hand: &Bundle) -> bool {
        hand.covers(&self.low) && self.high.covers(hand)
    }

    /// Whether the hand surely holds `b`: its lows cover it.
    #[must_use]
    pub fn surely_covers(&self, b: &Bundle) -> bool {
        self.low.covers(b)
    }

    /// Whether the hand may hold `b`: its highs cover it. If not, the hand
    /// surely cannot pay `b`.
    #[must_use]
    pub fn may_cover(&self, b: &Bundle) -> bool {
        self.high.covers(b)
    }

    /// Whether the table knows the hand card for card.
    #[must_use]
    pub fn is_exact(&self) -> bool {
        self.low == self.high
    }

    /// The bounds of one resource.
    #[must_use]
    pub fn bounds(&self, r: Resource) -> (u32, u32) {
        (self.low[r], self.high[r])
    }

    fn set(&mut self, r: Resource, (low, high): (u32, u32)) {
        self.low[r] = low;
        self.high[r] = high;
    }

    /// After the hand openly gains `b` ([`kernel::known_gain`]).
    pub fn gain(&mut self, b: &Bundle) {
        for (r, k) in b.iter() {
            self.set(r, kernel::known_gain(self.low[r], self.high[r], k));
        }
    }

    /// After the hand openly gives up `b` ([`kernel::known_loss`]).
    pub fn lose(&mut self, b: &Bundle) {
        for (r, k) in b.iter() {
            self.set(r, kernel::known_loss(self.low[r], self.high[r], k));
        }
    }

    /// Once the table sees that the hand holds at least `b`
    /// ([`kernel::known_at_least`]).
    pub fn holds_at_least(&mut self, b: &Bundle) {
        for (r, k) in b.iter() {
            self.set(r, kernel::known_at_least(self.low[r], self.high[r], k));
        }
    }

    /// Once the hand's amount of `r` is announced ([`kernel::revealed`]).
    pub fn reveal(&mut self, r: Resource, amount: u32) {
        self.set(r, kernel::revealed(amount));
    }

    /// After the hand loses one card the table does not see
    /// ([`kernel::hidden_loss`]).
    pub fn lose_unseen(&mut self) {
        self.low = Bundle(kernel::hidden_loss(self.low.0));
    }

    /// After the hand gains one card the table does not see
    /// ([`kernel::hidden_gain`]).
    pub fn gain_unseen(&mut self) {
        self.high = Bundle(kernel::hidden_gain(self.high.0));
    }

    /// The bounds narrowed by the hand's public card count `total`
    /// ([`kernel::tighten`]).
    #[must_use]
    pub fn tightened(self, total: u32) -> Self {
        let (low, high) = kernel::tighten(self.low.0, self.high.0, total);
        Self {
            low: Bundle(low),
            high: Bundle(high),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vague_hand_may_hold_anything_up_to_its_size() {
        let k = Knowledge::vague(3);
        assert!(k.contains(&Bundle::of(Resource::Salt, 3)));
        assert!(!k.contains(&Bundle::of(Resource::Salt, 4)));
        assert!(k.may_cover(&Bundle::of(Resource::Grain, 2)));
        assert!(!k.surely_covers(&Bundle::of(Resource::Grain, 1)));
        assert_eq!(k.tightened(3), k);
        assert!(Knowledge::vague(0).tightened(0).is_exact());
    }

    #[test]
    fn open_moves_keep_exact_knowledge_exact() {
        let mut k = Knowledge::exact(Bundle::of(Resource::Clay, 2));
        k.gain(&Bundle::of(Resource::Grain, 1));
        k.lose(&Bundle::of(Resource::Clay, 1));
        assert_eq!(
            k,
            Knowledge::exact(Bundle::from_pairs(&[
                (Resource::Clay, 1),
                (Resource::Grain, 1)
            ]))
        );
        assert!(k.surely_covers(&Bundle::of(Resource::Grain, 1)));
    }

    #[test]
    fn an_unseen_card_blurs_the_bounds_and_the_total_sharpens_them() {
        // Two clay known; one card is raided, unseen: it can only be clay.
        let mut k = Knowledge::exact(Bundle::of(Resource::Clay, 2));
        k.lose_unseen();
        assert_eq!(k.bounds(Resource::Clay), (1, 2));
        let k = k.tightened(1);
        assert_eq!(k, Knowledge::exact(Bundle::of(Resource::Clay, 1)));
        // The raider gains a card the table does not see.
        let mut thief = Knowledge::exact(Bundle::EMPTY);
        thief.gain_unseen();
        let thief = thief.tightened(1);
        assert_eq!(thief.high, Bundle([1; 5]));
        assert_eq!(thief.low, Bundle::EMPTY);
    }

    #[test]
    fn an_offer_shows_a_lower_bound_and_a_reveal_is_exact() {
        let mut k = Knowledge::vague(4);
        k.holds_at_least(&Bundle::of(Resource::Timber, 2));
        assert!(k.surely_covers(&Bundle::of(Resource::Timber, 2)));
        let k = k.tightened(4);
        assert_eq!(k.bounds(Resource::Salt), (0, 2));
        let mut k = k;
        k.reveal(Resource::Copper, 0);
        assert_eq!(k.bounds(Resource::Copper), (0, 0));
    }
}
