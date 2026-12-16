//! Verus proofs of the Tuple Isles arithmetic kernel (ADR 0003).
//!
//! Every function of `crates/isles/src/kernel.rs` is restated here, inside
//! `verus!`, with executable code that computes the same values by the same
//! steps (iterator chains become `while` loops, `let` chains become nested
//! `if`s), together with its specification and the lemmas behind it. The
//! ledger model at the end restates `Bundle::checked_add` / `checked_sub`
//! and `Ledger::pay` / `receive` / `transfer` from `crates/isles/src/game.rs`
//! over `[u32; 5]` arrays and proves that they conserve every resource.
//!
//! What is proved (the same predicates are property-tested against the real
//! code in `crates/isles/tests/kernel_refinement.rs`):
//!
//! - `discard_count`: 0 for at most 7 cards, otherwise half (rounded down);
//!   never more than the hand, and the player keeps at least half.
//! - `trade_rate`: always 2, 3 or 4; a special harbor gives 2; more harbors
//!   are never worse (`lemma_trade_rate_monotone`).
//! - `allot`: one payment per claim; no payment exceeds its claim; the
//!   payments never exceed the supply; a bank that can pay everyone pays
//!   everyone; a short bank with several claimants pays nobody.
//! - `below` is below its bound; `die_face` is between 1 and 6;
//!   `splitmix64` advances its state by the golden-ratio increment.
//! - `victory_points`: no overflow for the piece limits and monotone in
//!   every argument (`lemma_victory_points_monotone`).
//! - `holder_keeps` / `award_claimant`: the winner qualifies; anyone other
//!   than the holder only takes the award with a strictly highest count (a
//!   tie never passes it); a qualifying holder nobody beats keeps it; a
//!   strict qualifying leader always holds it.
//! - `setup_seat`: every step names a seat; steps `s` and `2n - 1 - s`
//!   name the same seat, and each seat is named by exactly those two steps.
//! - The ledger: `pay`, `receive` and `transfer` keep `bank + hands` of every
//!   resource constant, never underflow, succeed exactly when the payer can
//!   cover the bundle, and leave the ledger unchanged when they fail.
//! - Public card knowledge (ADR 0007): `known_gain`, `known_loss`,
//!   `known_at_least`, `revealed`, `hidden_loss`, `hidden_gain` and
//!   `tighten` are *sound*: if a hand's amount lies within `[low, high]`
//!   before a move and the move happens, it lies within the new bounds
//!   after (`lemma_*_sound`). `tighten` never loosens a bound, and after it
//!   `low <= high` for every resource whenever some hand fits the bounds and
//!   the public total.
use vstd::prelude::*;

verus! {

// ---------------------------------------------------------------------------
// discard_count
// ---------------------------------------------------------------------------

/// `kernel::discard_count`.
pub open spec fn spec_discard_count(hand_size: u32) -> u32 {
    if hand_size > 7 { (hand_size / 2) as u32 } else { 0 }
}

/// How many cards a player must give up when a 7 is rolled.
pub fn discard_count(hand_size: u32) -> (result: u32)
    ensures
        result == spec_discard_count(hand_size),
        hand_size <= 7 ==> result == 0,
        hand_size > 7 ==> result == hand_size / 2,
        result <= hand_size,
        hand_size - result >= result,
{
    if hand_size > 7 { hand_size / 2 } else { 0 }
}

// ---------------------------------------------------------------------------
// trade_rate
// ---------------------------------------------------------------------------

/// `kernel::trade_rate`.
pub open spec fn spec_trade_rate(has_generic_harbor: bool, has_special_harbor: bool) -> u32 {
    if has_special_harbor {
        2
    } else if has_generic_harbor {
        3
    } else {
        4
    }
}

/// Cards of one resource needed to buy one card from the bank.
pub fn trade_rate(has_generic_harbor: bool, has_special_harbor: bool) -> (result: u32)
    ensures
        result == spec_trade_rate(has_generic_harbor, has_special_harbor),
        result == 2 || result == 3 || result == 4,
        has_special_harbor ==> result == 2,
        !has_special_harbor && has_generic_harbor ==> result == 3,
        !has_special_harbor && !has_generic_harbor ==> result == 4,
{
    if has_special_harbor {
        2
    } else if has_generic_harbor {
        3
    } else {
        4
    }
}

/// More harbors never give a worse rate.
pub proof fn lemma_trade_rate_monotone(g1: bool, s1: bool, g2: bool, s2: bool)
    requires
        g1 ==> g2,
        s1 ==> s2,
    ensures
        spec_trade_rate(g2, s2) <= spec_trade_rate(g1, s1),
{
}

// ---------------------------------------------------------------------------
// allot
// ---------------------------------------------------------------------------

/// The sum of a sequence of counts.
pub open spec fn sum(s: Seq<u32>) -> int
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        sum(s.drop_last()) + s.last()
    }
}

/// How many counts are positive (the claimants).
pub open spec fn positives(s: Seq<u32>) -> nat
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        positives(s.drop_last()) + if s.last() > 0 { 1nat } else { 0nat }
    }
}

/// `kernel::allot`.
pub open spec fn spec_allot(demands: Seq<u32>, supply: u32) -> Seq<u32> {
    if sum(demands) <= supply {
        demands
    } else if positives(demands) == 1 {
        Seq::new(demands.len(), |i: int| if demands[i] > 0 { supply } else { 0u32 })
    } else {
        Seq::new(demands.len(), |i: int| 0u32)
    }
}

/// A sum of `u32`s lies between 0 and `len * u32::MAX`.
pub proof fn lemma_sum_bounds(s: Seq<u32>)
    ensures
        0 <= sum(s) <= s.len() * 0xFFFF_FFFF,
    decreases s.len(),
{
    if s.len() > 0 {
        lemma_sum_bounds(s.drop_last());
    }
}

/// A sum is at least each of its terms.
pub proof fn lemma_sum_ge_term(s: Seq<u32>, k: int)
    requires
        0 <= k < s.len(),
    ensures
        sum(s) >= s[k],
    decreases s.len(),
{
    lemma_sum_bounds(s.drop_last());
    if k < s.len() - 1 {
        lemma_sum_ge_term(s.drop_last(), k);
    }
}

/// If every term but `k` is zero, the sum is the `k`-th term.
pub proof fn lemma_sum_single(s: Seq<u32>, k: int)
    requires
        0 <= k < s.len(),
        forall|j: int| 0 <= j < s.len() && j != k ==> s[j] == 0,
    ensures
        sum(s) == s[k],
    decreases s.len(),
{
    if k == s.len() - 1 {
        lemma_sum_zero(s.drop_last());
    } else {
        lemma_sum_single(s.drop_last(), k);
    }
}

/// A sequence of zeros sums to zero.
pub proof fn lemma_sum_zero(s: Seq<u32>)
    requires
        forall|j: int| 0 <= j < s.len() ==> s[j] == 0,
    ensures
        sum(s) == 0,
    decreases s.len(),
{
    if s.len() > 0 {
        lemma_sum_zero(s.drop_last());
    }
}

/// With no claimant, every count is zero.
pub proof fn lemma_no_positives(s: Seq<u32>)
    requires
        positives(s) == 0,
    ensures
        forall|j: int| 0 <= j < s.len() ==> s[j] == 0,
    decreases s.len(),
{
    if s.len() > 0 {
        lemma_no_positives(s.drop_last());
        assert forall|j: int| 0 <= j < s.len() implies s[j] == 0 by {
            if j < s.len() - 1 {
                assert(s[j] == s.drop_last()[j]);
            }
        }
    }
}

/// With exactly one claimant, every other count is zero.
pub proof fn lemma_one_positive(s: Seq<u32>, k: int)
    requires
        positives(s) == 1,
        0 <= k < s.len(),
        s[k] > 0,
    ensures
        forall|j: int| 0 <= j < s.len() && j != k ==> s[j] == 0,
    decreases s.len(),
{
    let d = s.drop_last();
    if k == s.len() - 1 {
        lemma_no_positives(d);
        assert forall|j: int| 0 <= j < s.len() && j != k implies s[j] == 0 by {
            assert(s[j] == d[j]);
        }
    } else {
        if s.last() > 0 {
            // Then `d` would have no claimant, but `d[k] > 0`.
            lemma_no_positives(d);
            assert(d[k] == s[k]);
            assert(false);
        }
        lemma_one_positive(d, k);
        assert forall|j: int| 0 <= j < s.len() && j != k implies s[j] == 0 by {
            if j < s.len() - 1 {
                assert(s[j] == d[j]);
            }
        }
    }
}

/// How much of one resource each claimant receives from a bank holding
/// `supply` cards, when claimant `i` is owed `demands[i]`.
pub fn allot(demands: &[u32], supply: u32) -> (result: Vec<u32>)
    requires
        demands@.len() <= 0xFFFF_FFFF,
    ensures
        result@ == spec_allot(demands@, supply),
        result@.len() == demands@.len(),
        forall|i: int| 0 <= i < demands@.len() ==> result@[i] <= demands@[i],
        sum(result@) <= supply,
        sum(demands@) <= supply ==> result@ == demands@,
        positives(demands@) > 1 && sum(demands@) > supply ==> forall|i: int|
            0 <= i < result@.len() ==> result@[i] == 0,
{
    let ghost d = demands@;
    // let total: u64 = demands.iter().map(|&d| u64::from(d)).sum();
    let mut total: u64 = 0;
    let mut i: usize = 0;
    while i < demands.len()
        invariant
            i <= d.len(),
            d == demands@,
            d.len() <= 0xFFFF_FFFF,
            total == sum(d.subrange(0, i as int)),
        decreases d.len() - i,
    {
        proof {
            let next = d.subrange(0, i + 1);
            assert(next.drop_last() =~= d.subrange(0, i as int));
            lemma_sum_bounds(next);
        }
        total = total + demands[i] as u64;
        i = i + 1;
    }
    assert(d.subrange(0, d.len() as int) =~= d);
    if total <= supply as u64 {
        // return demands.to_vec();
        let mut copy: Vec<u32> = Vec::new();
        let mut j: usize = 0;
        while j < demands.len()
            invariant
                j <= d.len(),
                d == demands@,
                copy@ =~= d.subrange(0, j as int),
            decreases d.len() - j,
        {
            copy.push(demands[j]);
            j = j + 1;
        }
        assert(copy@ =~= d);
        return copy;
    }
    // let claimants = demands.iter().filter(|&&d| d > 0).count();
    let mut claimants: usize = 0;
    let mut i: usize = 0;
    while i < demands.len()
        invariant
            i <= d.len(),
            d == demands@,
            claimants == positives(d.subrange(0, i as int)),
            claimants <= i,
        decreases d.len() - i,
    {
        proof {
            assert(d.subrange(0, i + 1).drop_last() =~= d.subrange(0, i as int));
        }
        if demands[i] > 0 {
            claimants = claimants + 1;
        }
        i = i + 1;
    }
    let mut out: Vec<u32> = Vec::new();
    let mut j: usize = 0;
    if claimants == 1 {
        // demands.iter().map(|&d| if d > 0 { supply } else { 0 }).collect()
        while j < demands.len()
            invariant
                j <= d.len(),
                d == demands@,
                out@ =~= Seq::new(j as nat, |k: int| if d[k] > 0 { supply } else { 0u32 }),
            decreases d.len() - j,
        {
            out.push(if demands[j] > 0 { supply } else { 0 });
            j = j + 1;
        }
        proof {
            // The one claimant is owed the whole (excess) total.
            let k = choose|k: int| 0 <= k < d.len() && d[k] > 0;
            if !(exists|k: int| 0 <= k < d.len() && d[k] > 0) {
                assert forall|k: int| 0 <= k < d.len() implies d[k] == 0 by {}
                lemma_sum_zero(d);
                assert(false);
            }
            lemma_one_positive(d, k);
            lemma_sum_single(d, k);
            lemma_sum_single(out@, k);
            assert forall|i: int| #![auto] 0 <= i < d.len() implies out@[i] <= d[i] by {
                if i == k {
                    assert(out@[i] == supply);
                } else {
                    assert(d[i] == 0);
                }
            }
        }
    } else {
        // vec![0; demands.len()]
        while j < demands.len()
            invariant
                j <= d.len(),
                d == demands@,
                out@ =~= Seq::new(j as nat, |k: int| 0u32),
            decreases d.len() - j,
        {
            out.push(0);
            j = j + 1;
        }
        proof {
            lemma_sum_zero(out@);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// splitmix64, below, die_face
// ---------------------------------------------------------------------------

/// The `SplitMix64` increment.
pub const GOLDEN_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// One `SplitMix64` step: the next generator state and the output it yields.
pub fn splitmix64(state: u64) -> (result: (u64, u64))
    ensures
        result.0 == (state + GOLDEN_GAMMA) % 0x1_0000_0000_0000_0000,
{
    let next = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = next;
    z = (z ^ (z >> 30u64)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27u64)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (next, z ^ (z >> 31u64))
}

/// Maps generator output into `0..bound`.
pub fn below(output: u64, bound: u64) -> (result: u64)
    requires
        bound > 0,
    ensures
        result < bound,
        result == output % bound,
{
    output % bound
}

/// One die face from generator output.
pub fn die_face(output: u64) -> (result: u32)
    ensures
        1 <= result <= 6,
        result == output % 6 + 1,
{
    below(output, 6) as u32 + 1
}

// ---------------------------------------------------------------------------
// victory_points
// ---------------------------------------------------------------------------

/// `kernel::victory_points`, over the integers.
pub open spec fn spec_victory_points(outposts: int, citadels: int, monuments: int, awards: int) -> int {
    outposts + 2 * citadels + monuments + 2 * awards
}

/// Victory points from the parts that earn them. With at most 5 outposts,
/// 4 citadels, 5 monuments and 2 awards the sum is at most 22.
pub fn victory_points(outposts: u32, citadels: u32, monuments: u32, awards_held: u32) -> (result:
    u32)
    requires
        outposts <= 5,
        citadels <= 4,
        monuments <= 5,
        awards_held <= 2,
    ensures
        result == spec_victory_points(
            outposts as int,
            citadels as int,
            monuments as int,
            awards_held as int,
        ),
        result <= 22,
{
    outposts + 2 * citadels + monuments + 2 * awards_held
}

/// Building never loses points: the score is monotone in every argument.
pub proof fn lemma_victory_points_monotone(
    o1: int,
    c1: int,
    m1: int,
    a1: int,
    o2: int,
    c2: int,
    m2: int,
    a2: int,
)
    requires
        o1 <= o2,
        c1 <= c2,
        m1 <= m2,
        a1 <= a2,
    ensures
        spec_victory_points(o1, c1, m1, a1) <= spec_victory_points(o2, c2, m2, a2),
{
}

// ---------------------------------------------------------------------------
// holder_keeps, award_claimant
// ---------------------------------------------------------------------------

/// `kernel::holder_keeps`.
pub open spec fn spec_holder_keeps(holder_count: u32, best_other: u32, minimum: u32) -> bool {
    holder_count >= minimum && holder_count >= best_other
}

/// Whether the holder of a "most" award keeps it.
pub fn holder_keeps(holder_count: u32, best_other: u32, minimum: u32) -> (result: bool)
    ensures
        result == spec_holder_keeps(holder_count, best_other, minimum),
{
    holder_count >= minimum && holder_count >= best_other
}

/// The index `skip` names, or -1 for none.
pub open spec fn skip_index(skip: Option<usize>) -> int {
    match skip {
        Some(i) => i as int,
        None => -1,
    }
}

/// The highest count at an index other than `skip`, or 0 if there is none.
pub open spec fn best_excluding(s: Seq<u32>, skip: int) -> u32
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        let rest = best_excluding(s.drop_last(), skip);
        if s.len() - 1 == skip || s.last() <= rest {
            rest
        } else {
            s.last()
        }
    }
}

/// The best is at least every other count.
pub proof fn lemma_best_excluding_ge(s: Seq<u32>, skip: int)
    ensures
        forall|j: int| 0 <= j < s.len() && j != skip ==> s[j] <= best_excluding(s, skip),
    decreases s.len(),
{
    if s.len() > 0 {
        let d = s.drop_last();
        lemma_best_excluding_ge(d, skip);
        assert forall|j: int| 0 <= j < s.len() && j != skip implies s[j] <= best_excluding(
            s,
            skip,
        ) by {
            if j < s.len() - 1 {
                assert(s[j] == d[j]);
            }
        }
    }
}

/// The best is at most any bound on the other counts.
pub proof fn lemma_best_excluding_le(s: Seq<u32>, skip: int, v: u32)
    requires
        forall|j: int| 0 <= j < s.len() && j != skip ==> s[j] <= v,
    ensures
        best_excluding(s, skip) <= v,
    decreases s.len(),
{
    if s.len() > 0 {
        let d = s.drop_last();
        assert forall|j: int| 0 <= j < d.len() && j != skip implies d[j] <= v by {
            assert(d[j] == s[j]);
        }
        lemma_best_excluding_le(d, skip, v);
    }
}

/// How many counts equal `v`.
pub open spec fn count_equal(s: Seq<u32>, v: u32) -> nat
    decreases s.len(),
{
    if s.len() == 0 {
        0
    } else {
        count_equal(s.drop_last(), v) + if s.last() == v { 1nat } else { 0nat }
    }
}

/// With no count equal to `v`, none equals `v`.
pub proof fn lemma_count_equal_zero(s: Seq<u32>, v: u32)
    requires
        count_equal(s, v) == 0,
    ensures
        forall|j: int| 0 <= j < s.len() ==> s[j] != v,
    decreases s.len(),
{
    if s.len() > 0 {
        let d = s.drop_last();
        lemma_count_equal_zero(d, v);
        assert forall|j: int| 0 <= j < s.len() implies s[j] != v by {
            if j < s.len() - 1 {
                assert(s[j] == d[j]);
            }
        }
    }
}

/// With exactly one count equal to `v`, at `k`, no other count equals `v`.
pub proof fn lemma_count_equal_one(s: Seq<u32>, v: u32, k: int)
    requires
        count_equal(s, v) == 1,
        0 <= k < s.len(),
        s[k] == v,
    ensures
        forall|j: int| 0 <= j < s.len() && j != k ==> s[j] != v,
    decreases s.len(),
{
    let d = s.drop_last();
    if k == s.len() - 1 {
        lemma_count_equal_zero(d, v);
        assert forall|j: int| 0 <= j < s.len() && j != k implies s[j] != v by {
            assert(s[j] == d[j]);
        }
    } else {
        if s.last() == v {
            lemma_count_equal_zero(d, v);
            assert(d[k] == s[k]);
            assert(false);
        }
        lemma_count_equal_one(d, v, k);
        assert forall|j: int| 0 <= j < s.len() && j != k implies s[j] != v by {
            if j < s.len() - 1 {
                assert(s[j] == d[j]);
            }
        }
    }
}

/// `best_excluding` in code: the closure of `kernel::award_claimant`.
fn best_excluding_exec(counts: &[u32], skip: Option<usize>) -> (result: u32)
    ensures
        result == best_excluding(counts@, skip_index(skip)),
{
    let ghost s = counts@;
    let mut best: u32 = 0;
    let mut i: usize = 0;
    while i < counts.len()
        invariant
            i <= s.len(),
            s == counts@,
            best == best_excluding(s.subrange(0, i as int), skip_index(skip)),
        decreases s.len() - i,
    {
        proof {
            assert(s.subrange(0, i + 1).drop_last() =~= s.subrange(0, i as int));
        }
        let skipped = match skip {
            Some(k) => k == i,
            None => false,
        };
        if !skipped && counts[i] > best {
            best = counts[i];
        }
        i = i + 1;
    }
    assert(s.subrange(0, s.len() as int) =~= s);
    best
}

/// Nobody other than `i` has more than `s[i]`.
pub open spec fn unbeaten(s: Seq<u32>, i: int) -> bool {
    forall|j: int| 0 <= j < s.len() && j != i ==> s[j] <= s[i]
}

/// Everybody other than `i` has less than `s[i]`.
pub open spec fn strictly_ahead(s: Seq<u32>, i: int) -> bool {
    forall|j: int| 0 <= j < s.len() && j != i ==> s[j] < s[i]
}

/// Who should hold a "most" award, from everyone's counts and the current
/// holder (an index into `counts`).
pub fn award_claimant(counts: &[u32], holder: Option<usize>, minimum: u32) -> (result: Option<usize>)
    ensures
        // The winner is a real seat and qualifies.
        result matches Some(i) ==> i < counts@.len() && counts@[i as int] >= minimum,
        // Only the holder can win without a strictly highest count: a tie
        // never passes the award.
        result matches Some(i) ==> (holder != Some(i) ==> strictly_ahead(counts@, i as int)),
        // A qualifying holder nobody beats keeps it.
        holder matches Some(h) ==> (h < counts@.len() && counts@[h as int] >= minimum && unbeaten(
            counts@,
            h as int,
        ) ==> result == Some(h)),
        // A strict qualifying leader always holds it.
        forall|i: int| #![auto]
            0 <= i < counts@.len() && counts@[i] >= minimum && strictly_ahead(counts@, i)
                ==> result == Some(i as usize),
{
    let ghost s = counts@;
    if let Some(h) = holder {
        if h < counts.len() {
            let count = counts[h];
            let best = best_excluding_exec(counts, Some(h));
            proof {
                lemma_best_excluding_ge(s, h as int);
                if count >= minimum && unbeaten(s, h as int) {
                    lemma_best_excluding_le(s, h as int, count);
                }
            }
            if holder_keeps(count, best, minimum) {
                proof {
                    assert forall|i: int|
                        0 <= i < s.len() && s[i] >= minimum && #[trigger] strictly_ahead(s, i) implies i
                            == h by {
                        if i != h {
                            assert(s[i] <= best);
                            assert(s[h as int] < s[i]);
                        }
                    }
                }
                return Some(h);
            }
        }
    }
    let top = best_excluding_exec(counts, None);
    proof {
        lemma_best_excluding_ge(s, -1);
    }
    if top < minimum {
        return None;
    }
    // let mut leaders = counts.iter().enumerate().filter(|&(_, &c)| c == top);
    // let first = leaders.next().map(|(i, _)| i);
    // if leaders.next().is_some() { None } else { first }
    let mut first: Option<usize> = None;
    let mut leaders: usize = 0;
    let mut i: usize = 0;
    while i < counts.len()
        invariant
            i <= s.len(),
            s == counts@,
            leaders == count_equal(s.subrange(0, i as int), top),
            leaders <= i,
            leaders == 0 <==> first is None,
            first matches Some(f) ==> f < i && s[f as int] == top,
        decreases s.len() - i,
    {
        proof {
            assert(s.subrange(0, i + 1).drop_last() =~= s.subrange(0, i as int));
        }
        if counts[i] == top {
            if leaders == 0 {
                first = Some(i);
            }
            leaders = leaders + 1;
        }
        i = i + 1;
    }
    assert(s.subrange(0, s.len() as int) =~= s);
    proof {
        // A strict qualifying leader holds `top` and is its only holder.
        assert forall|i: int|
            0 <= i < s.len() && s[i] >= minimum && #[trigger] strictly_ahead(s, i) implies leaders == 1
                && first == Some(i as usize) by {
            lemma_best_excluding_le(s, -1, s[i]);
            assert(s[i] == top);
            lemma_count_equal_at_most_one(s, top, i);
            lemma_count_equal_pos(s, top, i);
            let f = first->Some_0 as int;
            lemma_count_equal_one(s, top, i);
            assert(s[f] == top);
        }
    }
    if leaders >= 2 {
        None
    } else {
        proof {
            if let Some(f) = first {
                lemma_count_equal_one(s, top, f as int);
                assert forall|j: int| 0 <= j < s.len() && j != f implies s[f as int] > s[j] by {
                    assert(s[j] <= top);
                }
            }
        }
        first
    }
}

/// A count equal to `v` is counted.
pub proof fn lemma_count_equal_pos(s: Seq<u32>, v: u32, k: int)
    requires
        0 <= k < s.len(),
        s[k] == v,
    ensures
        count_equal(s, v) >= 1,
    decreases s.len(),
{
    if k < s.len() - 1 {
        let d = s.drop_last();
        assert(d[k] == s[k]);
        lemma_count_equal_pos(d, v, k);
    }
}

/// If `s[k]` is strictly above every other count, at most one count equals it.
pub proof fn lemma_count_equal_at_most_one(s: Seq<u32>, v: u32, k: int)
    requires
        0 <= k < s.len(),
        s[k] == v,
        forall|j: int| 0 <= j < s.len() && j != k ==> s[j] < v,
    ensures
        count_equal(s, v) <= 1,
    decreases s.len(),
{
    let d = s.drop_last();
    if k == s.len() - 1 {
        lemma_count_equal_none_below(d, v);
    } else {
        assert forall|j: int| 0 <= j < d.len() && j != k implies d[j] < v by {
            assert(d[j] == s[j]);
        }
        lemma_count_equal_at_most_one(d, v, k);
        assert(count_equal(d, v) <= 1);
        assert(s.last() < v);
    }
}

/// No count equals `v` when every count is below it.
pub proof fn lemma_count_equal_none_below(s: Seq<u32>, v: u32)
    requires
        forall|j: int| 0 <= j < s.len() ==> s[j] < v,
    ensures
        count_equal(s, v) == 0,
    decreases s.len(),
{
    if s.len() > 0 {
        let d = s.drop_last();
        assert forall|j: int| 0 <= j < d.len() implies d[j] < v by {
            assert(d[j] == s[j]);
        }
        lemma_count_equal_none_below(d, v);
    }
}

// ---------------------------------------------------------------------------
// setup_seat
// ---------------------------------------------------------------------------

/// `kernel::setup_seat`.
pub open spec fn spec_setup_seat(players: int, step: int) -> int {
    if step < players {
        step
    } else {
        2 * players - 1 - step
    }
}

/// The order seats place their pieces in during setup: forward, then back.
pub fn setup_seat(players: u32, step: u32) -> (result: u32)
    requires
        2 <= players <= 4,
        step < 2 * players,
    ensures
        result == spec_setup_seat(players as int, step as int),
        result < players,
{
    if step < players {
        step
    } else {
        2 * players - 1 - step
    }
}

/// Steps `s` and `2n - 1 - s` name the same seat.
pub proof fn lemma_setup_seat_mirror(players: int, step: int)
    requires
        players >= 1,
        0 <= step < 2 * players,
    ensures
        spec_setup_seat(players, step) == spec_setup_seat(players, 2 * players - 1 - step),
{
}

/// Seat `seat` is named by exactly two steps, `seat` and `2n - 1 - seat`,
/// so every seat places exactly two outposts in setup.
pub proof fn lemma_setup_seat_twice(players: int, seat: int)
    requires
        players >= 1,
        0 <= seat < players,
    ensures
        seat != 2 * players - 1 - seat,
        forall|step: int|
            0 <= step < 2 * players ==> (spec_setup_seat(players, step) == seat <==> (step == seat
                || step == 2 * players - 1 - seat)),
{
}

// ---------------------------------------------------------------------------
// The ledger: hands and bank
// ---------------------------------------------------------------------------

/// A bundle covers another when it has at least as much of every resource.
pub open spec fn covers(a: [u32; 5], b: [u32; 5]) -> bool {
    forall|r: int| 0 <= r < 5 ==> a@[r] >= b@[r]
}

/// `Bundle::checked_sub`: `a - b`, or `None` if some slot would go negative.
pub fn checked_sub(a: &[u32; 5], b: &[u32; 5]) -> (result: Option<[u32; 5]>)
    ensures
        result is Some <==> covers(*a, *b),
        result matches Some(o) ==> forall|r: int| #![auto] 0 <= r < 5 ==> o@[r] == a@[r] - b@[r],
{
    let mut out: [u32; 5] = [0; 5];
    let mut i: usize = 0;
    while i < 5
        invariant
            i <= 5,
            forall|r: int| 0 <= r < i ==> a@[r] >= b@[r],
            forall|r: int| 0 <= r < i ==> #[trigger] out@[r] == a@[r] - b@[r],
        decreases 5 - i,
    {
        match a[i].checked_sub(b[i]) {
            Some(v) => {
                out[i] = v;
            },
            None => {
                return None;
            },
        }
        i = i + 1;
    }
    Some(out)
}

/// `Bundle::checked_add`: `a + b`, or `None` on overflow.
pub fn checked_add(a: &[u32; 5], b: &[u32; 5]) -> (result: Option<[u32; 5]>)
    ensures
        result is Some <==> forall|r: int| 0 <= r < 5 ==> a@[r] + b@[r] <= u32::MAX,
        result matches Some(o) ==> forall|r: int| #![auto] 0 <= r < 5 ==> o@[r] == a@[r] + b@[r],
{
    let mut out: [u32; 5] = [0; 5];
    let mut i: usize = 0;
    while i < 5
        invariant
            i <= 5,
            forall|r: int| 0 <= r < i ==> a@[r] + b@[r] <= u32::MAX,
            forall|r: int| 0 <= r < i ==> #[trigger] out@[r] == a@[r] + b@[r],
        decreases 5 - i,
    {
        match a[i].checked_add(b[i]) {
            Some(v) => {
                out[i] = v;
            },
            None => {
                return None;
            },
        }
        i = i + 1;
    }
    Some(out)
}

/// How much of resource `r` the hands hold together.
pub open spec fn column(hands: Seq<[u32; 5]>, r: int) -> int
    decreases hands.len(),
{
    if hands.len() == 0 {
        0
    } else {
        column(hands.drop_last(), r) + hands.last()@[r]
    }
}

/// Replacing one hand changes a column by the difference.
pub proof fn lemma_column_update(hands: Seq<[u32; 5]>, p: int, h: [u32; 5], r: int)
    requires
        0 <= p < hands.len(),
    ensures
        column(hands.update(p, h), r) == column(hands, r) - hands[p]@[r] + h@[r],
    decreases hands.len(),
{
    let u = hands.update(p, h);
    if p == hands.len() - 1 {
        assert(u.drop_last() =~= hands.drop_last());
    } else {
        assert(u.drop_last() =~= hands.drop_last().update(p, h));
        lemma_column_update(hands.drop_last(), p, h, r);
    }
}

/// A column is at least each hand's share of it.
pub proof fn lemma_column_ge(hands: Seq<[u32; 5]>, p: int, r: int)
    requires
        0 <= p < hands.len(),
        0 <= r < 5,
    ensures
        column(hands, r) >= hands[p]@[r],
    decreases hands.len(),
{
    lemma_column_nonneg(hands.drop_last(), r);
    if p < hands.len() - 1 {
        lemma_column_ge(hands.drop_last(), p, r);
    }
}

/// Columns are never negative.
pub proof fn lemma_column_nonneg(hands: Seq<[u32; 5]>, r: int)
    requires
        0 <= r < 5,
    ensures
        column(hands, r) >= 0,
    decreases hands.len(),
{
    if hands.len() > 0 {
        lemma_column_nonneg(hands.drop_last(), r);
    }
}

/// The ledger of `crates/isles/src/game.rs`: every hand and the bank. A
/// player is an index into `hands`.
pub struct Ledger {
    /// Each player's hand.
    pub hands: Vec<[u32; 5]>,
    /// The bank.
    pub bank: [u32; 5],
}

/// All of resource `r` in the game: the bank's plus every hand's.
pub open spec fn total(l: Ledger, r: int) -> int {
    l.bank@[r] + column(l.hands@, r)
}

/// Every resource's total fits a `u32` (the game has 19 of each).
pub open spec fn bounded(l: Ledger) -> bool {
    forall|r: int| 0 <= r < 5 ==> total(l, r) <= u32::MAX
}

/// Nothing is created or destroyed.
pub open spec fn conserved(before: Ledger, after: Ledger) -> bool {
    after.hands@.len() == before.hands@.len() && forall|r: int|
        0 <= r < 5 ==> total(after, r) == total(before, r)
}

impl Ledger {
    /// `Ledger::pay`: player `p` pays `b` to the bank.
    pub fn pay(&mut self, p: usize, b: &[u32; 5]) -> (ok: bool)
        requires
            p < old(self).hands@.len(),
            bounded(*old(self)),
        ensures
            ok <==> covers(old(self).hands@[p as int], *b),
            ok ==> conserved(*old(self), *final(self)) && bounded(*final(self)),
            ok ==> forall|r: int| #![auto]
                0 <= r < 5 ==> final(self).hands@[p as int]@[r] == old(self).hands@[p as int]@[r]
                    - b@[r] && final(self).bank@[r] == old(self).bank@[r] + b@[r],
            !ok ==> *final(self) == *old(self),
    {
        let ghost before = *self;
        let hand = self.hands[p];
        let rest = match checked_sub(&hand, b) {
            Some(rest) => rest,
            None => {
                return false;
            },
        };
        proof {
            assert forall|r: int| #![auto] 0 <= r < 5 implies self.bank@[r] + b@[r] <= u32::MAX by {
                lemma_column_ge(before.hands@, p as int, r);
                assert(total(before, r) <= u32::MAX);
                assert(hand@[r] >= b@[r]);
            }
        }
        self.hands.set(p, rest);
        let bank = match checked_add(&self.bank, b) {
            Some(bank) => bank,
            None => {
                return false;
            },
        };
        self.bank = bank;
        proof {
            assert forall|r: int| #![auto] 0 <= r < 5 implies total(*self, r) == total(before, r) by {
                lemma_column_update(before.hands@, p as int, rest, r);
            }
        }
        true
    }

    /// `Ledger::receive`: the bank pays `b` to player `p`.
    pub fn receive(&mut self, p: usize, b: &[u32; 5]) -> (ok: bool)
        requires
            p < old(self).hands@.len(),
            bounded(*old(self)),
        ensures
            ok <==> covers(old(self).bank, *b),
            ok ==> conserved(*old(self), *final(self)) && bounded(*final(self)),
            ok ==> forall|r: int| #![auto]
                0 <= r < 5 ==> final(self).hands@[p as int]@[r] == old(self).hands@[p as int]@[r]
                    + b@[r] && final(self).bank@[r] == old(self).bank@[r] - b@[r],
            !ok ==> *final(self) == *old(self),
    {
        let ghost before = *self;
        let bank = match checked_sub(&self.bank, b) {
            Some(bank) => bank,
            None => {
                return false;
            },
        };
        let hand = self.hands[p];
        proof {
            assert forall|r: int| 0 <= r < 5 implies hand@[r] + b@[r] <= u32::MAX by {
                lemma_column_ge(before.hands@, p as int, r);
                assert(total(before, r) <= u32::MAX);
                assert(before.bank@[r] >= b@[r]);
            }
        }
        let taken = match checked_add(&hand, b) {
            Some(taken) => taken,
            None => {
                return false;
            },
        };
        self.hands.set(p, taken);
        self.bank = bank;
        proof {
            assert forall|r: int| #![auto] 0 <= r < 5 implies total(*self, r) == total(before, r) by {
                lemma_column_update(before.hands@, p as int, taken, r);
            }
        }
        true
    }

    /// `Ledger::transfer`: `from` gives `b` to `to`.
    pub fn transfer(&mut self, from: usize, to: usize, b: &[u32; 5]) -> (ok: bool)
        requires
            from < old(self).hands@.len(),
            to < old(self).hands@.len(),
            bounded(*old(self)),
        ensures
            ok <==> covers(old(self).hands@[from as int], *b),
            ok ==> conserved(*old(self), *final(self)) && bounded(*final(self)),
            ok ==> final(self).bank == old(self).bank,
            ok && from != to ==> forall|r: int| #![auto]
                0 <= r < 5 ==> final(self).hands@[from as int]@[r] == old(
                    self,
                ).hands@[from as int]@[r] - b@[r] && final(self).hands@[to as int]@[r] == old(
                    self,
                ).hands@[to as int]@[r] + b@[r],
            !ok ==> *final(self) == *old(self),
    {
        let ghost before = *self;
        let giver = self.hands[from];
        let rest = match checked_sub(&giver, b) {
            Some(rest) => rest,
            None => {
                return false;
            },
        };
        self.hands.set(from, rest);
        let ghost middle = *self;
        proof {
            assert forall|r: int| #![auto] 0 <= r < 5 implies column(middle.hands@, r) == column(
                before.hands@,
                r,
            ) - b@[r] by {
                lemma_column_update(before.hands@, from as int, rest, r);
            }
        }
        let taker = self.hands[to];
        proof {
            assert forall|r: int| 0 <= r < 5 implies taker@[r] + b@[r] <= u32::MAX by {
                lemma_column_ge(middle.hands@, to as int, r);
                assert(total(before, r) <= u32::MAX);
                assert(column(middle.hands@, r) == column(before.hands@, r) - b@[r]);
            }
        }
        let given = match checked_add(&taker, b) {
            Some(given) => given,
            None => {
                return false;
            },
        };
        self.hands.set(to, given);
        proof {
            assert forall|r: int| #![auto] 0 <= r < 5 implies total(*self, r) == total(before, r) by {
                lemma_column_update(middle.hands@, to as int, given, r);
            }
        }
        true
    }
}


// ---------------------------------------------------------------------------
// Public card knowledge: an interval [low, high] around every hand amount
// ---------------------------------------------------------------------------

/// `u32::saturating_add`.
pub open spec fn sat_add(a: u32, b: u32) -> u32 {
    if a + b > u32::MAX {
        u32::MAX
    } else {
        (a + b) as u32
    }
}

/// `u32::saturating_sub`.
pub open spec fn sat_sub(a: u32, b: u32) -> u32 {
    if a < b {
        0
    } else {
        (a - b) as u32
    }
}

/// `u32::saturating_add`, in code.
fn saturating_add(a: u32, b: u32) -> (result: u32)
    ensures
        result == sat_add(a, b),
{
    if a > u32::MAX - b {
        u32::MAX
    } else {
        a + b
    }
}

/// `u32::saturating_sub`, in code.
fn saturating_sub(a: u32, b: u32) -> (result: u32)
    ensures
        result == sat_sub(a, b),
{
    if a < b {
        0
    } else {
        a - b
    }
}

/// `kernel::known_gain`: the bounds after a player openly gains `k` cards
/// of a resource.
pub fn known_gain(low: u32, high: u32, k: u32) -> (result: (u32, u32))
    ensures
        result == (sat_add(low, k), sat_add(high, k)),
{
    (saturating_add(low, k), saturating_add(high, k))
}

/// Sound: an amount within the bounds, after gaining `k`, is within the
/// new bounds.
pub proof fn lemma_known_gain_sound(low: u32, high: u32, k: u32, amount: int)
    requires
        low <= amount <= high,
        amount + k <= u32::MAX,
    ensures
        sat_add(low, k) <= amount + k <= sat_add(high, k),
{
}

/// `kernel::known_loss`: the bounds after a player openly gives up `k`
/// cards of a resource.
pub fn known_loss(low: u32, high: u32, k: u32) -> (result: (u32, u32))
    ensures
        result == (sat_sub(low, k), sat_sub(high, k)),
{
    (saturating_sub(low, k), saturating_sub(high, k))
}

/// Sound: a player can only give up cards they hold (`k <= amount`), and
/// what is left is within the new bounds.
pub proof fn lemma_known_loss_sound(low: u32, high: u32, k: u32, amount: int)
    requires
        low <= amount <= high,
        k <= amount,
    ensures
        sat_sub(low, k) <= amount - k <= sat_sub(high, k),
{
}

/// `kernel::known_at_least`: the bounds once the table sees that a player
/// holds at least `k` cards of a resource (they offered them).
pub fn known_at_least(low: u32, high: u32, k: u32) -> (result: (u32, u32))
    ensures
        result == (if k > low { k } else { low }, high),
{
    (if k > low { k } else { low }, high)
}

/// Sound: an amount of at least `k` within the bounds is within the new
/// bounds.
pub proof fn lemma_known_at_least_sound(low: u32, high: u32, k: u32, amount: int)
    requires
        low <= amount <= high,
        k <= amount,
    ensures
        (if k > low { k } else { low }) <= amount <= high,
{
}

/// `kernel::revealed`: the bounds once an amount is announced exactly.
pub fn revealed(amount: u32) -> (result: (u32, u32))
    ensures
        result == (amount, amount),
{
    (amount, amount)
}

/// Sound: the announced amount is within `[amount, amount]`.
pub proof fn lemma_revealed_sound(amount: u32)
    ensures
        revealed_spec(amount).0 <= amount <= revealed_spec(amount).1,
{
}

/// `kernel::revealed`, as a specification.
pub open spec fn revealed_spec(amount: u32) -> (u32, u32) {
    (amount, amount)
}

/// Every amount lies within its bounds.
pub open spec fn within(lows: [u32; 5], highs: [u32; 5], amounts: [u32; 5]) -> bool {
    forall|r: int| 0 <= r < 5 ==> lows@[r] <= #[trigger] amounts@[r] <= highs@[r]
}

/// `after` is `before` with one card of resource `r` taken away.
pub open spec fn one_less(before: [u32; 5], after: [u32; 5], r: int) -> bool {
    &&& 0 <= r < 5
    &&& after@[r] + 1 == before@[r]
    &&& forall|s: int| 0 <= s < 5 && s != r ==> #[trigger] after@[s] == before@[s]
}

/// `kernel::hidden_loss`: the lows after a player loses one card whose
/// resource the table does not see (a storm raid takes it).
pub fn hidden_loss(lows: [u32; 5]) -> (result: [u32; 5])
    ensures
        forall|r: int| 0 <= r < 5 ==> #[trigger] result@[r] == sat_sub(lows@[r], 1),
{
    let mut out: [u32; 5] = lows;
    let mut i: usize = 0;
    while i < 5
        invariant
            i <= 5,
            forall|r: int| 0 <= r < i ==> #[trigger] out@[r] == sat_sub(lows@[r], 1),
        decreases 5 - i,
    {
        out[i] = saturating_sub(lows[i], 1);
        i = i + 1;
    }
    out
}

/// Sound: whichever card was lost, the hand after is within the new lows
/// and the old highs.
pub proof fn lemma_hidden_loss_sound(
    lows: [u32; 5],
    highs: [u32; 5],
    before: [u32; 5],
    after: [u32; 5],
    lost: int,
)
    requires
        within(lows, highs, before),
        one_less(before, after, lost),
    ensures
        forall|r: int| 0 <= r < 5 ==> sat_sub(lows@[r], 1) <= #[trigger] after@[r] <= highs@[r],
{
    assert forall|r: int| 0 <= r < 5 implies sat_sub(lows@[r], 1) <= #[trigger] after@[r]
        <= highs@[r] by {
        assert(lows@[r] <= before@[r] <= highs@[r]);
    }
}

/// `kernel::hidden_gain`: the highs after a player gains one card whose
/// resource the table does not see (a storm raid gives it).
pub fn hidden_gain(highs: [u32; 5]) -> (result: [u32; 5])
    ensures
        forall|r: int| 0 <= r < 5 ==> #[trigger] result@[r] == sat_add(highs@[r], 1),
{
    let mut out: [u32; 5] = highs;
    let mut i: usize = 0;
    while i < 5
        invariant
            i <= 5,
            forall|r: int| 0 <= r < i ==> #[trigger] out@[r] == sat_add(highs@[r], 1),
        decreases 5 - i,
    {
        out[i] = saturating_add(highs[i], 1);
        i = i + 1;
    }
    out
}

/// Sound: whichever card was gained, the hand after is within the old lows
/// and the new highs.
pub proof fn lemma_hidden_gain_sound(
    lows: [u32; 5],
    highs: [u32; 5],
    before: [u32; 5],
    after: [u32; 5],
    gained: int,
)
    requires
        within(lows, highs, before),
        one_less(after, before, gained),
    ensures
        forall|r: int| 0 <= r < 5 ==> lows@[r] <= #[trigger] after@[r] <= sat_add(highs@[r], 1),
{
    assert forall|r: int| 0 <= r < 5 implies lows@[r] <= #[trigger] after@[r] <= sat_add(
        highs@[r],
        1,
    ) by {
        assert(lows@[r] <= before@[r] <= highs@[r]);
    }
}

/// The sum of a five-resource array.
pub open spec fn sum5(a: [u32; 5]) -> int {
    a@[0] + a@[1] + a@[2] + a@[3] + a@[4]
}

/// `kernel::tighten`'s new low for resource `r`: at least what the public
/// total leaves when every other resource is at its high.
pub open spec fn tight_low(lows: [u32; 5], highs: [u32; 5], total: u32, r: int) -> int {
    let floor = total - (sum5(highs) - highs@[r]);
    if floor > lows@[r] {
        floor
    } else {
        lows@[r] as int
    }
}

/// `kernel::tighten`'s new high for resource `r`: at most what the public
/// total leaves when every other resource is at its low.
pub open spec fn tight_high(lows: [u32; 5], highs: [u32; 5], total: u32, r: int) -> int {
    let room = total - (sum5(lows) - lows@[r]);
    if room < 0 {
        0
    } else if room < highs@[r] {
        room
    } else {
        highs@[r] as int
    }
}

/// `kernel::tighten`: narrows every resource's bounds with the public total
/// of the hand.
pub fn tighten(lows: [u32; 5], highs: [u32; 5], total: u32) -> (result: ([u32; 5], [u32; 5]))
    ensures
        forall|r: int|
            0 <= r < 5 ==> #[trigger] result.0@[r] == tight_low(lows, highs, total, r)
                && result.1@[r] == tight_high(lows, highs, total, r),
{
    let sum_low: u64 = lows[0] as u64 + lows[1] as u64 + lows[2] as u64 + lows[3] as u64
        + lows[4] as u64;
    let sum_high: u64 = highs[0] as u64 + highs[1] as u64 + highs[2] as u64 + highs[3] as u64
        + highs[4] as u64;
    let mut new_lows: [u32; 5] = lows;
    let mut new_highs: [u32; 5] = highs;
    let mut i: usize = 0;
    while i < 5
        invariant
            i <= 5,
            sum_low == sum5(lows),
            sum_high == sum5(highs),
            forall|r: int|
                0 <= r < i ==> #[trigger] new_lows@[r] == tight_low(lows, highs, total, r)
                    && new_highs@[r] == tight_high(lows, highs, total, r),
        decreases 5 - i,
    {
        proof {
            assert(0 <= i < 5);
            assert(lows@[i as int] <= sum_low);
            assert(highs@[i as int] <= sum_high);
        }
        let others_low = sum_low - lows[i] as u64;
        let room: u64 = if total as u64 > others_low {
            total as u64 - others_low
        } else {
            0
        };
        new_highs[i] = if room < highs[i] as u64 {
            room as u32
        } else {
            highs[i]
        };
        let others_high = sum_high - highs[i] as u64;
        let floor: u64 = if total as u64 > others_high {
            total as u64 - others_high
        } else {
            0
        };
        new_lows[i] = if floor > lows[i] as u64 {
            floor as u32
        } else {
            lows[i]
        };
        proof {
            assert(new_lows@[i as int] == tight_low(lows, highs, total, i as int));
            assert(new_highs@[i as int] == tight_high(lows, highs, total, i as int));
        }
        i = i + 1;
    }
    (new_lows, new_highs)
}

/// Sound and consistent: for any hand within the bounds whose cards add up
/// to the public total, every amount is within the tightened bounds, which
/// are never looser than before; so a tightened low never exceeds its high.
pub proof fn lemma_tighten_sound(
    lows: [u32; 5],
    highs: [u32; 5],
    total: u32,
    amounts: [u32; 5],
    r: int,
)
    requires
        within(lows, highs, amounts),
        sum5(amounts) == total,
        0 <= r < 5,
    ensures
        tight_low(lows, highs, total, r) <= amounts@[r] <= tight_high(lows, highs, total, r),
        lows@[r] <= tight_low(lows, highs, total, r),
        tight_high(lows, highs, total, r) <= highs@[r],
        tight_low(lows, highs, total, r) <= tight_high(lows, highs, total, r),
{
    assert(lows@[0] <= amounts@[0] <= highs@[0]);
    assert(lows@[1] <= amounts@[1] <= highs@[1]);
    assert(lows@[2] <= amounts@[2] <= highs@[2]);
    assert(lows@[3] <= amounts@[3] <= highs@[3]);
    assert(lows@[4] <= amounts@[4] <= highs@[4]);
    if r == 0 {
    } else if r == 1 {
    } else if r == 2 {
    } else if r == 3 {
    } else {
        assert(r == 4);
    }
}

} // verus!
