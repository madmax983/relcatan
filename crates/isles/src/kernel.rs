//! The arithmetic core of the rules: small pure functions whose properties
//! are proved in `verify/verus/kernel.rs` (see ADR 0003).
//!
//! The Verus file restates each function with its specification; the
//! `refines_*` tests below and in `tests/kernel_refinement.rs` check that the
//! code here computes the same values as the proved definitions. Keep the two
//! in step: change a function here only together with its proof.

/// How many cards a player must give up when a 7 is rolled.
///
/// Proved: `0` for at most 7 cards; otherwise `hand / 2` (rounded down), so
/// the player keeps at least half and never discards a card they lack.
#[must_use]
pub const fn discard_count(hand_size: u32) -> u32 {
    if hand_size > 7 { hand_size / 2 } else { 0 }
}

/// Cards of one resource needed to buy one card from the bank.
///
/// Proved: always 2, 3 or 4, and never worse with more harbors.
#[must_use]
pub const fn trade_rate(has_generic_harbor: bool, has_special_harbor: bool) -> u32 {
    if has_special_harbor {
        2
    } else if has_generic_harbor {
        3
    } else {
        4
    }
}

/// How much of one resource each claimant receives from a bank holding
/// `supply` cards, when claimant `i` is owed `demands[i]`.
///
/// The island rule: if the bank can pay everyone, everyone is paid; if it
/// cannot and only one player is owed, that player takes what is left;
/// otherwise nobody is paid.
///
/// Proved: each payment is at most the claim, and the payments together
/// never exceed the supply (so the bank never goes negative).
#[must_use]
pub fn allot(demands: &[u32], supply: u32) -> Vec<u32> {
    let total: u64 = demands.iter().map(|&d| u64::from(d)).sum();
    if total <= u64::from(supply) {
        return demands.to_vec();
    }
    let claimants = demands.iter().filter(|&&d| d > 0).count();
    if claimants == 1 {
        demands
            .iter()
            .map(|&d| if d > 0 { supply } else { 0 })
            .collect()
    } else {
        vec![0; demands.len()]
    }
}

/// One `SplitMix64` step: the next generator state and the output it yields.
///
/// The whole game's randomness comes from this generator, whose state is
/// stored in the `GAME` relvar: a saved game resumes the same sequence, and a
/// seed replays a game exactly.
#[must_use]
pub const fn splitmix64(state: u64) -> (u64, u64) {
    let next = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = next;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (next, z ^ (z >> 31))
}

/// Maps generator output into `0..bound` (bound > 0).
///
/// Proved: the result is below `bound`.
#[must_use]
pub const fn below(output: u64, bound: u64) -> u64 {
    output % bound
}

/// One die face from generator output.
///
/// Proved: between 1 and 6.
#[must_use]
pub const fn die_face(output: u64) -> u32 {
    below(output, 6) as u32 + 1
}

/// Victory points from the parts that earn them.
///
/// Proved: monotone in every argument, so building never loses points.
#[must_use]
pub const fn victory_points(outposts: u32, citadels: u32, monuments: u32, awards_held: u32) -> u32 {
    outposts + 2 * citadels + monuments + 2 * awards_held
}

/// Whether the holder of a "most" award keeps it, given the holder's new
/// count, the best count among the others and the minimum to qualify.
///
/// Proved (with [`award_claimant`]): the award never passes on a tie.
#[must_use]
pub const fn holder_keeps(holder_count: u32, best_other: u32, minimum: u32) -> bool {
    holder_count >= minimum && holder_count >= best_other
}

/// Who should hold a "most" award, from everyone's counts and the current
/// holder (an index into `counts`).
///
/// - The holder keeps it while they still qualify and nobody beats them.
/// - Otherwise it goes to the single player with the highest qualifying count.
/// - If that top count is tied (or nobody qualifies), nobody holds it.
#[must_use]
pub fn award_claimant(counts: &[u32], holder: Option<usize>, minimum: u32) -> Option<usize> {
    let best_excluding = |skip: Option<usize>| {
        counts
            .iter()
            .enumerate()
            .filter(|&(i, _)| Some(i) != skip)
            .map(|(_, &c)| c)
            .max()
            .unwrap_or(0)
    };
    if let Some(h) = holder
        && let Some(&count) = counts.get(h)
        && holder_keeps(count, best_excluding(Some(h)), minimum)
    {
        return Some(h);
    }
    let top = best_excluding(None);
    if top < minimum {
        return None;
    }
    let mut leaders = counts.iter().enumerate().filter(|&(_, &c)| c == top);
    let first = leaders.next().map(|(i, _)| i);
    if leaders.next().is_some() {
        None
    } else {
        first
    }
}

/// The order seats place their pieces in during setup: forward, then back
/// (`0 1 2 3 3 2 1 0` for four players).
#[must_use]
pub const fn setup_seat(players: u32, step: u32) -> u32 {
    if step < players {
        step
    } else {
        2 * players - 1 - step
    }
}

// ---- public card knowledge (ADR 0007) -------------------------------------------
//
// What the whole table can deduce about one hand is, per resource, an
// interval `[low, high]` that always contains the real amount. Each function
// below updates the interval for one kind of public event, and each is
// proved *sound*: if the amount was within the bounds before the event, it
// is within the new bounds after.

/// The bounds after a player openly gains `k` cards of a resource.
///
/// Proved sound: an amount within `[low, high]` that gains `k` is within
/// the result.
#[must_use]
pub const fn known_gain(low: u32, high: u32, k: u32) -> (u32, u32) {
    (low.saturating_add(k), high.saturating_add(k))
}

/// The bounds after a player openly gives up `k` cards of a resource.
///
/// Proved sound: a player only gives cards they hold (`k <= amount`), and
/// the amount left is within the result.
#[must_use]
pub const fn known_loss(low: u32, high: u32, k: u32) -> (u32, u32) {
    (low.saturating_sub(k), high.saturating_sub(k))
}

/// The bounds once the table sees that a player holds at least `k` cards of
/// a resource (for example, because they offered them in a trade).
///
/// Proved sound for every amount of at least `k` within `[low, high]`.
#[must_use]
pub const fn known_at_least(low: u32, high: u32, k: u32) -> (u32, u32) {
    (if k > low { k } else { low }, high)
}

/// The bounds once an amount is announced exactly.
#[must_use]
pub const fn revealed(amount: u32) -> (u32, u32) {
    (amount, amount)
}

/// Every resource's low after a player loses one card whose resource the
/// table does not see (a storm raid): each low drops by one (never below
/// zero); the highs do not change.
///
/// Proved sound whichever card was lost.
#[must_use]
pub fn hidden_loss(lows: [u32; 5]) -> [u32; 5] {
    lows.map(|low| low.saturating_sub(1))
}

/// Every resource's high after a player gains one card whose resource the
/// table does not see (a storm raid): each high rises by one; the lows do
/// not change.
///
/// Proved sound whichever card was gained.
#[must_use]
pub fn hidden_gain(highs: [u32; 5]) -> [u32; 5] {
    highs.map(|high| high.saturating_add(1))
}

/// Narrows a hand's bounds with its public card count `total`.
///
/// For every resource `r`, in one pass over the bounds given:
///
/// - `high[r]` becomes at most `total` minus the other resources' lows;
/// - `low[r]` becomes at least `total` minus the other resources' highs.
///
/// Proved sound (every hand within the bounds that holds `total` cards is
/// within the result), never looser than the bounds given, and consistent:
/// if any such hand exists, every new low is at most its new high.
#[must_use]
pub fn tighten(lows: [u32; 5], highs: [u32; 5], total: u32) -> ([u32; 5], [u32; 5]) {
    let sum_low: u64 = lows.iter().map(|&l| u64::from(l)).sum();
    let sum_high: u64 = highs.iter().map(|&h| u64::from(h)).sum();
    let total = u64::from(total);
    let mut new_lows = lows;
    let mut new_highs = highs;
    for r in 0..5 {
        let room = total.saturating_sub(sum_low - u64::from(lows[r]));
        if room < u64::from(highs[r]) {
            // `room` is below a `u32`, so it fits one.
            new_highs[r] = room as u32;
        }
        let floor = total.saturating_sub(sum_high - u64::from(highs[r]));
        if floor > u64::from(lows[r]) {
            // `floor` is at most `total`, a `u32`.
            new_lows[r] = floor as u32;
        }
    }
    (new_lows, new_highs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discard_rule() {
        assert_eq!(discard_count(0), 0);
        assert_eq!(discard_count(7), 0);
        assert_eq!(discard_count(8), 4);
        assert_eq!(discard_count(9), 4);
        assert_eq!(discard_count(20), 10);
    }

    #[test]
    fn trade_rates() {
        assert_eq!(trade_rate(false, false), 4);
        assert_eq!(trade_rate(true, false), 3);
        assert_eq!(trade_rate(false, true), 2);
        assert_eq!(trade_rate(true, true), 2);
    }

    #[test]
    fn allot_pays_everyone_when_it_can() {
        assert_eq!(allot(&[1, 2, 0], 3), vec![1, 2, 0]);
    }

    #[test]
    fn allot_single_claimant_takes_the_rest() {
        assert_eq!(allot(&[0, 4, 0], 3), vec![0, 3, 0]);
    }

    #[test]
    fn allot_shortage_pays_nobody() {
        assert_eq!(allot(&[2, 2], 3), vec![0, 0]);
    }

    #[test]
    fn splitmix_is_deterministic_and_moves() {
        let (s1, o1) = splitmix64(42);
        let (s2, o2) = splitmix64(42);
        assert_eq!((s1, o1), (s2, o2));
        let (_, o3) = splitmix64(s1);
        assert_ne!(o1, o3);
    }

    #[test]
    fn dice_faces_are_one_to_six() {
        let mut state = 7;
        let mut seen = [false; 7];
        for _ in 0..600 {
            let (next, out) = splitmix64(state);
            state = next;
            let face = die_face(out);
            assert!((1..=6).contains(&face));
            seen[face as usize] = true;
        }
        assert!(seen[1..].iter().all(|&s| s));
    }

    #[test]
    fn points() {
        assert_eq!(victory_points(2, 1, 1, 1), 7);
    }

    #[test]
    fn award_rules() {
        // Nobody qualifies.
        assert_eq!(award_claimant(&[2, 4, 1], None, 5), None);
        // A single leader takes it.
        assert_eq!(award_claimant(&[2, 6, 1], None, 5), Some(1));
        // A tie for the lead with no holder: nobody.
        assert_eq!(award_claimant(&[6, 6, 1], None, 5), None);
        // The holder keeps it on a tie.
        assert_eq!(award_claimant(&[6, 6, 1], Some(0), 5), Some(0));
        // Beaten: it passes.
        assert_eq!(award_claimant(&[6, 7, 1], Some(0), 5), Some(1));
        // The holder falls below the minimum and others tie: nobody.
        assert_eq!(award_claimant(&[3, 5, 5], Some(0), 5), None);
    }

    #[test]
    fn knowledge_moves() {
        assert_eq!(known_gain(1, 3, 2), (3, 5));
        assert_eq!(known_loss(1, 3, 2), (0, 1));
        assert_eq!(known_at_least(1, 3, 2), (2, 3));
        assert_eq!(known_at_least(2, 3, 1), (2, 3));
        assert_eq!(revealed(4), (4, 4));
        assert_eq!(hidden_loss([0, 1, 2, 0, 5]), [0, 0, 1, 0, 4]);
        assert_eq!(hidden_gain([0, 1, 2, 0, 5]), [1, 2, 3, 1, 6]);
        assert_eq!(
            tighten([1, 0, 0, 0, 0], [3; 5], 1),
            ([1, 0, 0, 0, 0], [1, 0, 0, 0, 0])
        );
    }

    #[test]
    fn snake_order() {
        let order: Vec<u32> = (0..8).map(|s| setup_seat(4, s)).collect();
        assert_eq!(order, vec![0, 1, 2, 3, 3, 2, 1, 0]);
    }
}
