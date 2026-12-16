//! Properties of random games: every listed move (and every well-formed
//! trade offer) applies, cards are conserved, nobody gets stuck, building
//! never costs the builder points, the same seed and choices replay the
//! same game, and any move at all is either applied or refused without a
//! trace.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Bundle, EdgeId, PlayerId, Resource, TileId, VertexId};
use proptest::prelude::*;
use rules_support::{
    G, assert_conserved, assert_knowledge_sound, new_game, points, snapshot, some_offer,
};

/// Case count: `default`, or `ISLES_PROPTEST_CASES` for a deeper search
/// (for example `ISLES_PROPTEST_CASES=500 cargo test --release --test properties`).
fn cases(default: u32) -> ProptestConfig {
    let n = std::env::var("ISLES_PROPTEST_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default);
    ProptestConfig::with_cases(n)
}

/// Picks a legal move for the first awaiting player from `choice`,
/// preferring anything but ending the turn three times in four, and now and
/// then a trade offer (which the answer then accepts or declines, as listed).
fn pick(game: &G, choice: u32) -> Option<(PlayerId, Action)> {
    let awaiting = game.awaiting().unwrap();
    let &p = awaiting.first()?;
    let actions = game.legal_actions(p).unwrap();
    assert!(!actions.is_empty(), "player {p} is stuck");
    if (choice >> 8).is_multiple_of(8)
        && let Some(offer) = some_offer(game, p, u64::from(choice >> 11))
    {
        return Some((p, offer));
    }
    let busy: Vec<&Action> = actions.iter().filter(|a| **a != Action::EndTurn).collect();
    let a = if !busy.is_empty() && !(choice >> 16).is_multiple_of(4) {
        busy[choice as usize % busy.len()].clone()
    } else {
        actions[choice as usize % actions.len()].clone()
    };
    Some((p, a))
}

const fn is_build(a: &Action) -> bool {
    matches!(
        a,
        Action::BuildOutpost(_) | Action::BuildCauseway(_) | Action::BuildCitadel(_)
    )
}

/// Checks that whoever must move can.
fn assert_not_stuck(game: &G) {
    let awaiting = game.awaiting().unwrap();
    if game.winner().unwrap().is_some() {
        assert_eq!(awaiting, [] as [isles::PlayerId; 0]);
        return;
    }
    assert!(!awaiting.is_empty(), "nobody may move");
    for p in awaiting {
        assert!(
            !game.legal_actions(p).unwrap().is_empty(),
            "player {p} has no move in {:?}",
            game.turn_state().unwrap().phase
        );
    }
}

fn play(seed: u64, players: usize, choices: &[u32]) -> G {
    let mut game = new_game(seed, players);
    for &c in choices {
        let Some((p, a)) = pick(&game, c) else { break };
        let before = is_build(&a).then(|| points(&game, p));
        if let Err(e) = game.apply(p, &a) {
            panic!("listed move {a:?} by {p} refused: {e}");
        }
        assert_conserved(&game);
        assert_knowledge_sound(&game);
        assert_not_stuck(&game);
        if let Some(before) = before {
            assert!(points(&game, p) >= before, "{a:?} cost {p} points");
        }
    }
    game
}

proptest! {
    #![proptest_config(cases(16))]

    #[test]
    fn random_legal_play_keeps_every_invariant(
        seed in 0u64..10_000,
        players in 2usize..=4,
        choices in prop::collection::vec(any::<u32>(), 100..300),
    ) {
        play(seed, players, &choices);
    }
}

proptest! {
    #![proptest_config(cases(4))]

    #[test]
    fn the_same_seed_and_choices_replay_the_same_game(
        seed in 0u64..10_000,
        players in 2usize..=4,
        choices in prop::collection::vec(any::<u32>(), 40..100),
    ) {
        let a = play(seed, players, &choices);
        let b = play(seed, players, &choices);
        prop_assert_eq!(a.log(10_000).unwrap(), b.log(10_000).unwrap());
        prop_assert_eq!(snapshot(&a), snapshot(&b));
    }
}

fn bundle() -> impl Strategy<Value = Bundle> {
    prop::array::uniform5(0u32..3).prop_map(Bundle)
}

fn resource() -> impl Strategy<Value = Resource> {
    prop::sample::select(Resource::ALL.to_vec())
}

/// Any move at all, legal or not.
fn any_action() -> impl Strategy<Value = Action> {
    prop_oneof![
        (-1i64..56).prop_map(|v| Action::BuildOutpost(VertexId(v))),
        (-1i64..74).prop_map(|e| Action::BuildCauseway(EdgeId(e))),
        (-1i64..56).prop_map(|v| Action::BuildCitadel(VertexId(v))),
        Just(Action::BuyCharter),
        Just(Action::PlayWarden),
        Just(Action::PlaySurveyor),
        (resource(), resource()).prop_map(|(a, b)| Action::PlayBounty(a, b)),
        resource().prop_map(Action::PlayDecree),
        Just(Action::Roll),
        bundle().prop_map(Action::Discard),
        ((-1i64..20), prop::option::of(0i64..5)).prop_map(|(t, v)| Action::MoveStorm {
            tile: TileId(t),
            victim: v.map(PlayerId),
        }),
        (resource(), resource()).prop_map(|(give, get)| Action::BankTrade { give, get }),
        ((0i64..5), bundle(), bundle()).prop_map(|(w, give, get)| Action::OfferTrade {
            with: PlayerId(w),
            give,
            get,
        }),
        Just(Action::AcceptTrade),
        Just(Action::DeclineTrade),
        Just(Action::EndTurn),
    ]
}

proptest! {
    #![proptest_config(cases(10))]

    /// Interleaves legal play with arbitrary moves by arbitrary players: an
    /// arbitrary move is either applied (and every invariant still holds)
    /// or refused as a rule violation with every relvar unchanged. A
    /// database error here would mean the engine missed a rule the schema
    /// caught.
    #[test]
    fn arbitrary_moves_apply_or_leave_no_trace(
        seed in 0u64..10_000,
        players in 2usize..=4,
        steps in prop::collection::vec((any::<u32>(), 0i64..5, any_action()), 60..200),
    ) {
        let mut game = new_game(seed, players);
        for (choice, who, wild) in steps {
            let before = snapshot(&game);
            match game.apply(PlayerId(who), &wild) {
                Ok(_) => {
                    assert_conserved(&game);
                    assert_not_stuck(&game);
                }
                Err(e) => {
                    prop_assert!(e.is_rule_violation(), "{:?} by {}: {}", wild, who, e);
                    prop_assert_eq!(&snapshot(&game), &before, "{:?} left a trace", wild);
                }
            }
            // Half the cases play to win, so late-game states get fuzzed too.
            let legal = if seed % 2 == 0 { pick(&game, choice) } else { greedy(&game, choice) };
            let Some((p, a)) = legal else { break };
            game.apply(p, &a).unwrap();
        }
    }
}

/// A policy that plays to win: upgrade, settle, buy, play, trade, then
/// whatever `choice` picks.
fn greedy(game: &G, choice: u32) -> Option<(PlayerId, Action)> {
    let awaiting = game.awaiting().unwrap();
    let &p = awaiting.first()?;
    let actions = game.legal_actions(p).unwrap();
    assert!(!actions.is_empty(), "player {p} is stuck");
    let rank = |a: &Action| match a {
        Action::BuildCitadel(_) => 0,
        Action::BuildOutpost(_) => 1,
        Action::BuyCharter => 2,
        Action::PlayWarden
        | Action::PlaySurveyor
        | Action::PlayBounty(..)
        | Action::PlayDecree(_) => 3,
        Action::BuildCauseway(_) => 4,
        Action::BankTrade { .. } => 5,
        _ => 6,
    };
    let best = actions.iter().map(rank).min()?;
    let top: Vec<&Action> = actions.iter().filter(|a| rank(a) == best).collect();
    // Causeways and trades only sometimes, so turns end.
    if best >= 4 && choice.is_multiple_of(3) {
        let rest: Vec<&Action> = actions.iter().filter(|a| rank(a) == 6).collect();
        if let Some(a) = rest.first() {
            return Some((p, (*a).clone()));
        }
    }
    Some((p, top[choice as usize % top.len()].clone()))
}

proptest! {
    #![proptest_config(cases(3))]

    /// Whole games played to win end with exactly one winner at 10 or more
    /// points, reached on their own turn, with every invariant intact.
    #[test]
    fn whole_games_end_with_a_winner(seed in 0u64..10_000, players in 2usize..=4) {
        let mut game = new_game(seed, players);
        let mut rng = isles::rng::Rng::new(seed);
        for _ in 0..3000 {
            let Some((p, a)) = greedy(&game, rng.next_u64() as u32) else { break };
            let before = is_build(&a).then(|| points(&game, p));
            if let Err(e) = game.apply(p, &a) {
                panic!("listed move {a:?} by {p} refused: {e}");
            }
            assert_conserved(&game);
            assert_not_stuck(&game);
            if let Some(before) = before {
                prop_assert!(points(&game, p) >= before);
            }
        }
        let winner = game.winner().unwrap();
        prop_assert!(winner.is_some(), "no winner after 3000 moves");
        let w = winner.unwrap();
        prop_assert!(points(&game, w) >= 10);
        prop_assert_eq!(game.turn_state().unwrap().current, w);
        prop_assert_eq!(game.turn_state().unwrap().phase, isles::Phase::Over);
    }
}
