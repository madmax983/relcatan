//! Refinement tests: the Rust kernel satisfies exactly the specifications
//! proved in `verify/verus/kernel.rs` (ADR 0003).
//!
//! Each property below restates one `ensures` clause (or lemma) of the
//! Verus file as a predicate over the real functions in
//! `crates/isles/src/kernel.rs`, so a change to the code that breaks a
//! proved property fails here even before `cargo xtask verus` runs. The
//! ledger model's conservation proof rests on `Bundle::checked_sub` and
//! `Bundle::checked_add`, whose contracts are checked after it, and the
//! public card knowledge functions (ADR 0007) close the file: each is
//! checked against its definition and its soundness lemma.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::Bundle;
use isles::kernel::{
    allot, award_claimant, below, die_face, discard_count, hidden_gain, hidden_loss, holder_keeps,
    known_at_least, known_gain, known_loss, revealed, setup_seat, splitmix64, tighten, trade_rate,
    victory_points,
};
use proptest::prelude::*;

/// `sum` in the Verus file, without overflow.
fn sum(s: &[u32]) -> u64 {
    s.iter().map(|&d| u64::from(d)).sum()
}

/// `positives` in the Verus file: how many claimants there are.
fn positives(s: &[u32]) -> usize {
    s.iter().filter(|&&d| d > 0).count()
}

/// `strictly_ahead` in the Verus file.
fn strictly_ahead(s: &[u32], i: usize) -> bool {
    (0..s.len()).all(|j| j == i || s[j] < s[i])
}

/// `unbeaten` in the Verus file.
fn unbeaten(s: &[u32], i: usize) -> bool {
    (0..s.len()).all(|j| j == i || s[j] <= s[i])
}

/// `spec_victory_points` in the Verus file, over wide integers.
fn spec_victory_points(o: u32, c: u32, m: u32, a: u32) -> u64 {
    u64::from(o) + 2 * u64::from(c) + u64::from(m) + 2 * u64::from(a)
}

/// `spec_trade_rate` in the Verus file.
const fn spec_trade_rate(generic: bool, special: bool) -> u32 {
    if special {
        2
    } else if generic {
        3
    } else {
        4
    }
}

/// Demands: a few claimants with small claims (so shortages, single
/// claimants and exact fits all occur) or any `u32` claims.
fn demands() -> impl Strategy<Value = Vec<u32>> {
    prop_oneof![
        prop::collection::vec(0u32..6, 0..6),
        prop::collection::vec(any::<u32>(), 0..6),
    ]
}

fn bundle() -> impl Strategy<Value = Bundle> {
    prop_oneof![
        prop::array::uniform5(0u32..25).prop_map(Bundle),
        prop::array::uniform5(any::<u32>()).prop_map(Bundle),
    ]
}

// ---- discard_count ------------------------------------------------------------

proptest! {
    #[test]
    fn discard_count_meets_its_spec(hand in any::<u32>()) {
        let result = discard_count(hand);
        prop_assert_eq!(result, if hand > 7 { hand / 2 } else { 0 });
        if hand <= 7 {
            prop_assert_eq!(result, 0);
        } else {
            prop_assert_eq!(result, hand / 2);
        }
        prop_assert!(result <= hand);
        prop_assert!(hand - result >= result, "keeps at least half");
    }
}

#[test]
fn discard_count_edges() {
    assert_eq!(discard_count(7), 0);
    assert_eq!(discard_count(8), 4);
    assert_eq!(discard_count(u32::MAX), u32::MAX / 2);
}

// ---- trade_rate -----------------------------------------------------------------

#[test]
fn trade_rate_meets_its_spec() {
    let flags = [false, true];
    for generic in flags {
        for special in flags {
            let result = trade_rate(generic, special);
            assert_eq!(result, spec_trade_rate(generic, special));
            assert!([2, 3, 4].contains(&result));
            if special {
                assert_eq!(result, 2);
            }
        }
    }
}

#[test]
fn trade_rate_is_monotone_in_harbors() {
    // Bits 0..4 of `case` are (g1, s1, g2, s2): all 16 combinations.
    for case in 0u8..16 {
        let [g1, s1, g2, s2] = [0, 1, 2, 3].map(|bit| case & (1 << bit) != 0);
        if (!g1 || g2) && (!s1 || s2) {
            assert!(
                trade_rate(g2, s2) <= trade_rate(g1, s1),
                "{g1} {s1} {g2} {s2}"
            );
        }
    }
}

// ---- allot ------------------------------------------------------------------------

proptest! {
    #[test]
    fn allot_meets_its_spec(demands in demands(), supply in prop_oneof![0u32..12, any::<u32>()]) {
        let result = allot(&demands, supply);
        prop_assert_eq!(result.len(), demands.len());
        for (paid, owed) in result.iter().zip(&demands) {
            prop_assert!(paid <= owed);
        }
        prop_assert!(sum(&result) <= u64::from(supply));
        if sum(&demands) <= u64::from(supply) {
            prop_assert_eq!(&result, &demands);
        } else if positives(&demands) == 1 {
            let expected: Vec<u32> = demands.iter().map(|&d| if d > 0 { supply } else { 0 }).collect();
            prop_assert_eq!(&result, &expected);
        } else {
            prop_assert!(positives(&demands) > 1);
            prop_assert!(result.iter().all(|&p| p == 0));
        }
    }
}

#[test]
fn allot_edges() {
    assert_eq!(allot(&[], 0), Vec::<u32>::new());
    assert_eq!(allot(&[0, 0], 0), vec![0, 0]);
    assert_eq!(allot(&[u32::MAX, u32::MAX], u32::MAX), vec![0, 0]);
    assert_eq!(allot(&[0, u32::MAX], 3), vec![0, 3]);
}

// ---- splitmix64, below, die_face -------------------------------------------------

proptest! {
    #[test]
    fn splitmix64_advances_by_the_golden_gamma(state in any::<u64>()) {
        let (next, _) = splitmix64(state);
        prop_assert_eq!(next, state.wrapping_add(0x9E37_79B9_7F4A_7C15));
    }

    #[test]
    fn below_is_below_its_bound(output in any::<u64>(), bound in 1u64..) {
        let result = below(output, bound);
        prop_assert!(result < bound);
        prop_assert_eq!(result, output % bound);
    }

    #[test]
    fn die_face_is_one_to_six(output in any::<u64>()) {
        let result = die_face(output);
        prop_assert!((1..=6).contains(&result));
        prop_assert_eq!(u64::from(result), output % 6 + 1);
    }
}

#[test]
fn below_and_die_face_edges() {
    assert_eq!(below(u64::MAX, 1), 0);
    assert_eq!(below(u64::MAX, u64::MAX), 0);
    assert_eq!(die_face(0), 1);
    assert_eq!(die_face(5), 6);
    assert_eq!(die_face(u64::MAX), (u64::MAX % 6 + 1) as u32);
}

// ---- victory_points ---------------------------------------------------------------

proptest! {
    #[test]
    fn victory_points_meet_their_spec(o in 0u32..=5, c in 0u32..=4, m in 0u32..=5, a in 0u32..=2) {
        let result = victory_points(o, c, m, a);
        prop_assert_eq!(u64::from(result), spec_victory_points(o, c, m, a));
        prop_assert!(result <= 22);
    }

    #[test]
    fn victory_points_are_monotone(
        lo in (0u32..=5, 0u32..=4, 0u32..=5, 0u32..=2),
        up in (0u32..=5, 0u32..=4, 0u32..=5, 0u32..=2),
    ) {
        let hi = (lo.0.max(up.0), lo.1.max(up.1), lo.2.max(up.2), lo.3.max(up.3));
        prop_assert!(victory_points(lo.0, lo.1, lo.2, lo.3) <= victory_points(hi.0, hi.1, hi.2, hi.3));
    }
}

#[test]
fn victory_points_maximum_is_22() {
    assert_eq!(victory_points(5, 4, 5, 2), 22);
    assert_eq!(victory_points(0, 0, 0, 0), 0);
}

// ---- holder_keeps, award_claimant ----------------------------------------------------

proptest! {
    #[test]
    fn holder_keeps_meets_its_spec(h in 0u32..10, best in 0u32..10, minimum in 0u32..10) {
        prop_assert_eq!(holder_keeps(h, best, minimum), h >= minimum && h >= best);
    }

    #[test]
    fn award_claimant_meets_its_spec(
        counts in prop::collection::vec(0u32..8, 0..6),
        holder in prop::option::of(0usize..7),
        minimum in 0u32..8,
    ) {
        let result = award_claimant(&counts, holder, minimum);
        if let Some(i) = result {
            // The winner is a real seat and qualifies.
            prop_assert!(i < counts.len());
            prop_assert!(counts[i] >= minimum);
            // A tie never passes the award.
            if holder != Some(i) {
                prop_assert!(strictly_ahead(&counts, i));
            }
        }
        // A qualifying holder nobody beats keeps it.
        if let Some(h) = holder
            && h < counts.len()
            && counts[h] >= minimum
            && unbeaten(&counts, h)
        {
            prop_assert_eq!(result, Some(h));
        }
        // A strict qualifying leader always holds it.
        for i in 0..counts.len() {
            if counts[i] >= minimum && strictly_ahead(&counts, i) {
                prop_assert_eq!(result, Some(i));
            }
        }
    }
}

#[test]
fn award_claimant_edges() {
    // No players: nobody, even with no minimum.
    assert_eq!(award_claimant(&[], None, 0), None);
    // A holder index past the end is ignored.
    assert_eq!(award_claimant(&[6, 2], Some(9), 5), Some(0));
    // Everyone tied at zero with no minimum: nobody.
    assert_eq!(award_claimant(&[0, 0], None, 0), None);
    // The holder ties a challenger: the holder keeps it.
    assert_eq!(award_claimant(&[5, 5], Some(1), 5), Some(1));
}

// ---- setup_seat -----------------------------------------------------------------------

#[test]
fn setup_seat_meets_its_spec() {
    for players in 2..=4u32 {
        for step in 0..2 * players {
            let seat = setup_seat(players, step);
            assert!(seat < players);
            // Steps `s` and `2n - 1 - s` name the same seat.
            assert_eq!(seat, setup_seat(players, 2 * players - 1 - step));
        }
        // Each seat is named by exactly the steps `seat` and `2n - 1 - seat`.
        for seat in 0..players {
            let steps: Vec<u32> = (0..2 * players)
                .filter(|&s| setup_seat(players, s) == seat)
                .collect();
            assert_eq!(steps, vec![seat, 2 * players - 1 - seat]);
        }
    }
}

// ---- the ledger's bundle arithmetic ----------------------------------------------------

proptest! {
    #[test]
    fn checked_sub_meets_its_spec(a in bundle(), b in bundle()) {
        let result = a.checked_sub(&b);
        prop_assert_eq!(result.is_some(), a.covers(&b));
        prop_assert_eq!(a.covers(&b), (0..5).all(|r| a.0[r] >= b.0[r]));
        if let Some(o) = result {
            for r in 0..5 {
                prop_assert_eq!(o.0[r], a.0[r] - b.0[r]);
            }
        }
    }

    #[test]
    fn checked_add_meets_its_spec(a in bundle(), b in bundle()) {
        let result = a.checked_add(&b);
        let fits = (0..5).all(|r| u32::try_from(u64::from(a.0[r]) + u64::from(b.0[r])).is_ok());
        prop_assert_eq!(result.is_some(), fits);
        if let Some(o) = result {
            for r in 0..5 {
                prop_assert_eq!(o.0[r], a.0[r] + b.0[r]);
            }
        }
    }

    /// Paying a covered bundle to the bank and back conserves the total of
    /// every resource, as the ledger model proves for `pay` and `receive`.
    #[test]
    fn pay_then_receive_conserves(hand in bundle(), bank in prop::array::uniform5(0u32..100).prop_map(Bundle), b in bundle()) {
        let Some(rest) = hand.checked_sub(&b) else {
            prop_assert!(!hand.covers(&b));
            return Ok(());
        };
        if let Some(new_bank) = bank.checked_add(&b) {
            for r in 0..5 {
                prop_assert_eq!(
                    u64::from(rest.0[r]) + u64::from(new_bank.0[r]),
                    u64::from(hand.0[r]) + u64::from(bank.0[r])
                );
            }
            let back = new_bank.checked_sub(&b).expect("the bank holds what it was paid");
            prop_assert_eq!(back, bank);
            prop_assert_eq!(rest.checked_add(&b), Some(hand));
        }
    }
}

// ---- public card knowledge -----------------------------------------------------------

/// `sat_add` in the Verus file.
const fn sat_add(a: u32, b: u32) -> u32 {
    a.saturating_add(b)
}

/// `sat_sub` in the Verus file.
const fn sat_sub(a: u32, b: u32) -> u32 {
    a.saturating_sub(b)
}

/// `sum5` in the Verus file, without overflow.
fn sum5(a: [u32; 5]) -> i64 {
    a.iter().map(|&x| i64::from(x)).sum()
}

/// `tight_low` in the Verus file.
fn tight_low(lows: [u32; 5], highs: [u32; 5], total: u32, r: usize) -> i64 {
    let floor = i64::from(total) - (sum5(highs) - i64::from(highs[r]));
    floor.max(i64::from(lows[r]))
}

/// `tight_high` in the Verus file.
fn tight_high(lows: [u32; 5], highs: [u32; 5], total: u32, r: usize) -> i64 {
    let room = i64::from(total) - (sum5(lows) - i64::from(lows[r]));
    if room < 0 {
        0
    } else {
        room.min(i64::from(highs[r]))
    }
}

/// Small amounts (cards in a hand) or any `u32`.
fn amount() -> impl Strategy<Value = u32> {
    prop_oneof![0u32..25, any::<u32>()]
}

/// A hand, with bounds around it: `lows <= hand <= highs`.
fn bounded_hand() -> impl Strategy<Value = ([u32; 5], [u32; 5], [u32; 5])> {
    (
        prop::array::uniform5(0u32..20),
        prop::array::uniform5(0u32..20),
        prop::array::uniform5(0u32..20),
    )
        .prop_map(|(hand, below, above)| {
            let lows = std::array::from_fn(|r| hand[r] - below[r].min(hand[r]));
            let highs = std::array::from_fn(|r| hand[r] + above[r]);
            (lows, highs, hand)
        })
}

fn within(lows: [u32; 5], highs: [u32; 5], hand: [u32; 5]) -> bool {
    (0..5).all(|r| lows[r] <= hand[r] && hand[r] <= highs[r])
}

proptest! {
    #[test]
    fn known_gain_meets_its_spec_and_is_sound(low in amount(), high in amount(), k in amount(), amount in amount()) {
        prop_assert_eq!(known_gain(low, high, k), (sat_add(low, k), sat_add(high, k)));
        if low <= amount && amount <= high && amount.checked_add(k).is_some() {
            let (lo, hi) = known_gain(low, high, k);
            prop_assert!(lo <= amount + k && amount + k <= hi);
        }
    }

    #[test]
    fn known_loss_meets_its_spec_and_is_sound(low in amount(), high in amount(), k in amount(), amount in amount()) {
        prop_assert_eq!(known_loss(low, high, k), (sat_sub(low, k), sat_sub(high, k)));
        if low <= amount && amount <= high && k <= amount {
            let (lo, hi) = known_loss(low, high, k);
            prop_assert!(lo <= amount - k && amount - k <= hi);
        }
    }

    #[test]
    fn known_at_least_meets_its_spec_and_is_sound(low in amount(), high in amount(), k in amount(), amount in amount()) {
        prop_assert_eq!(known_at_least(low, high, k), (if k > low { k } else { low }, high));
        if low <= amount && amount <= high && k <= amount {
            let (lo, hi) = known_at_least(low, high, k);
            prop_assert!(lo <= amount && amount <= hi);
        }
    }

    #[test]
    fn revealed_meets_its_spec_and_is_sound(amount in amount()) {
        let (lo, hi) = revealed(amount);
        prop_assert_eq!((lo, hi), (amount, amount));
        prop_assert!(lo <= amount && amount <= hi);
    }

    #[test]
    fn hidden_loss_meets_its_spec_and_is_sound((lows, highs, hand) in bounded_hand(), lost in 0usize..5) {
        let result = hidden_loss(lows);
        for r in 0..5 {
            prop_assert_eq!(result[r], sat_sub(lows[r], 1));
        }
        if hand[lost] > 0 {
            let mut after = hand;
            after[lost] -= 1;
            prop_assert!(within(result, highs, after));
        }
    }

    #[test]
    fn hidden_gain_meets_its_spec_and_is_sound((lows, highs, hand) in bounded_hand(), gained in 0usize..5) {
        let result = hidden_gain(highs);
        for r in 0..5 {
            prop_assert_eq!(result[r], sat_add(highs[r], 1));
        }
        let mut after = hand;
        after[gained] += 1;
        prop_assert!(within(lows, result, after));
    }

    #[test]
    fn tighten_meets_its_spec(lows in prop::array::uniform5(amount()), highs in prop::array::uniform5(amount()), total in amount()) {
        let (new_lows, new_highs) = tighten(lows, highs, total);
        for r in 0..5 {
            prop_assert_eq!(i64::from(new_lows[r]), tight_low(lows, highs, total, r));
            prop_assert_eq!(i64::from(new_highs[r]), tight_high(lows, highs, total, r));
        }
    }

    /// `lemma_tighten_sound`: every hand within the bounds that adds up to
    /// the total stays within the tightened bounds, which are never looser
    /// and never cross.
    #[test]
    fn tighten_is_sound((lows, highs, hand) in bounded_hand()) {
        let total = hand.iter().sum();
        let (new_lows, new_highs) = tighten(lows, highs, total);
        prop_assert!(within(new_lows, new_highs, hand));
        for r in 0..5 {
            prop_assert!(lows[r] <= new_lows[r]);
            prop_assert!(new_highs[r] <= highs[r]);
            prop_assert!(new_lows[r] <= new_highs[r]);
        }
    }
}

#[test]
fn tighten_uses_the_total() {
    // Six cards, five of which are surely timber and clay: at most one of
    // anything else, and the timber and clay highs shrink to what is left.
    let lows = [3, 2, 0, 0, 0];
    let highs = [6, 6, 6, 6, 6];
    let (new_lows, new_highs) = tighten(lows, highs, 6);
    assert_eq!(new_lows, [3, 2, 0, 0, 0]);
    assert_eq!(new_highs, [4, 3, 1, 1, 1]);
    // An empty hand is known exactly.
    assert_eq!(tighten([0; 5], [9; 5], 0), ([0; 5], [0; 5]));
    // Highs that add up to the total are exact.
    assert_eq!(
        tighten([0; 5], [1, 2, 0, 0, 1], 4),
        ([1, 2, 0, 0, 1], [1, 2, 0, 0, 1])
    );
}
