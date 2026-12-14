//! The dice: production (citadels, the storm, the bank's supply) and the 7
//! (discards, then the storm, then the main phase).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use std::collections::{BTreeMap, BTreeSet};

use isles::{
    Action, BuildingKind, Bundle, Event, GameError, Phase, PlayerId, Resource, TileId, VertexId,
};
use rules_support::{
    Geo, P0, P1, P2, Scenario, assert_conserved, b, hands, ok, plenty, refused, rng_for_dice,
};

const SEED: u64 = 17;

fn produced(events: &[Event]) -> BTreeMap<PlayerId, Bundle> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Produced { player, bundle } => Some((*player, *bundle)),
            _ => None,
        })
        .collect()
}

#[test]
fn every_roll_pays_what_the_geometry_says() {
    let geo = Geo::new(SEED);
    let spots = geo.spread(9, &BTreeSet::new());
    let buildings: Vec<(VertexId, PlayerId, BuildingKind)> = spots
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let kind = if i % 2 == 0 {
                BuildingKind::Outpost
            } else {
                BuildingKind::Citadel
            };
            (v, PlayerId(i as i64 % 3), kind)
        })
        .collect();
    // The storm sits on a producing hex next to the first building.
    let storm = geo
        .hexes_at(spots[0])
        .into_iter()
        .find(|h| h.token.is_some())
        .unwrap()
        .id;
    let mut blocked_something = false;
    for sum in (2..=12).filter(|&s| s != 7) {
        let mut s = Scenario::new(SEED, 3)
            .phase(Phase::Roll)
            .storm(storm)
            .next_roll(sum);
        s.buildings.clone_from(&buildings);
        let mut game = s.build();
        let expected = geo.expected_claims(&buildings, storm, sum);
        blocked_something |= geo.expected_claims(&buildings, TileId(-1), sum) != expected;
        assert_eq!(game.production(sum).unwrap(), expected, "roll {sum}");
        let events = ok(&mut game, P0, &Action::Roll);
        let (d1, d2) = game.dice().unwrap().unwrap();
        assert_eq!(d1 + d2, sum);
        assert!(events.contains(&Event::Rolled { player: P0, d1, d2 }));
        let expected: BTreeMap<PlayerId, Bundle> = expected
            .into_iter()
            .filter(|(_, b)| !b.is_empty())
            .collect();
        assert_eq!(produced(&events), expected, "roll {sum}");
        for (p, hand) in hands(&game).into_iter().enumerate() {
            assert_eq!(
                hand,
                expected
                    .get(&PlayerId(p as i64))
                    .copied()
                    .unwrap_or_default(),
                "roll {sum}, player {p}"
            );
        }
        assert_conserved(&game);
        let st = game.turn_state().unwrap();
        assert_eq!((st.phase, st.rolled), (Phase::Main, true));
    }
    assert!(blocked_something, "the storm should have blocked a claim");
}

/// A hex, its token and resource, and a corner of it that no other hex with
/// the same token touches.
fn lone(geo: &Geo) -> (TileId, u32, Resource, VertexId) {
    let (t, v) = geo.lone_corner(&BTreeSet::new());
    let h = geo.hex(t);
    (t, h.token.unwrap(), h.terrain.resource().unwrap(), v)
}

#[test]
fn a_citadel_collects_twice_what_an_outpost_does() {
    let geo = Geo::new(SEED);
    let (_, token, r, v) = lone(&geo);
    for (kind, n) in [(BuildingKind::Outpost, 1), (BuildingKind::Citadel, 2)] {
        let mut s = Scenario::new(SEED, 2).phase(Phase::Roll).next_roll(token);
        s.buildings.push((v, P0, kind));
        let mut game = s.build();
        ok(&mut game, P0, &Action::Roll);
        assert_eq!(game.hand(P0).unwrap()[r], n, "{kind}");
    }
}

#[test]
fn the_storm_blocks_its_hex() {
    let geo = Geo::new(SEED);
    let (t, token, r, v) = lone(&geo);
    let mut game = Scenario::new(SEED, 2)
        .phase(Phase::Roll)
        .citadel(v, P0)
        .storm(t)
        .next_roll(token)
        .build();
    assert_eq!(game.production(token).unwrap().get(&P0).map(|b| b[r]), None);
    let events = ok(&mut game, P0, &Action::Roll);
    assert_eq!(game.hand(P0).unwrap()[r], 0);
    assert!(produced(&events).is_empty(), "{events:?}");
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
}

/// A hex with two corners that are not neighbours, and that no other hex of
/// the same token touches.
fn two_claim_corners(geo: &Geo) -> (TileId, u32, Resource, VertexId, VertexId) {
    for h in &geo.island.hexes {
        let Some(token) = h.token else { continue };
        let lone: Vec<VertexId> = h
            .corners
            .iter()
            .copied()
            .filter(|&v| {
                geo.hexes_at(v)
                    .iter()
                    .all(|o| o.id == h.id || o.token != Some(token))
            })
            .collect();
        for &a in &lone {
            for &c in &lone {
                if a != c && !geo.neighbors(a).contains(&c) {
                    return (h.id, token, h.terrain.resource().unwrap(), a, c);
                }
            }
        }
    }
    panic!("no hex with two lone corners")
}

fn shortage_game(
    bank_left: u32,
    second_claimant: bool,
    citadel: bool,
) -> isles::Game<relvar::InMemoryEngine> {
    let geo = Geo::new(SEED);
    let (_, token, r, a, c) = two_claim_corners(&geo);
    let mut s = Scenario::new(SEED, 3)
        .phase(Phase::Roll)
        .next_roll(token)
        .hand(P2, Bundle::of(r, 19 - bank_left));
    s.buildings.push((
        a,
        P0,
        if citadel {
            BuildingKind::Citadel
        } else {
            BuildingKind::Outpost
        },
    ));
    if second_claimant {
        s = s.outpost(c, P1);
    }
    s.build()
}

fn shortage_resource() -> Resource {
    two_claim_corners(&Geo::new(SEED)).2
}

#[test]
fn a_short_bank_pays_nobody_when_several_are_owed() {
    let r = shortage_resource();
    let mut game = shortage_game(1, true, false);
    let events = ok(&mut game, P0, &Action::Roll);
    assert!(events.contains(&Event::Shortage(r)), "{events:?}");
    assert_eq!(game.hand(P0).unwrap()[r], 0);
    assert_eq!(game.hand(P1).unwrap()[r], 0);
    assert_eq!(game.bank().unwrap()[r], 1);
    assert_conserved(&game);
}

#[test]
fn a_bank_with_exactly_enough_pays_everyone() {
    let r = shortage_resource();
    let mut game = shortage_game(2, true, false);
    let events = ok(&mut game, P0, &Action::Roll);
    assert!(!events.contains(&Event::Shortage(r)));
    assert_eq!(game.hand(P0).unwrap()[r], 1);
    assert_eq!(game.hand(P1).unwrap()[r], 1);
    assert_eq!(game.bank().unwrap()[r], 0);
}

#[test]
fn a_single_claimant_takes_what_is_left() {
    let r = shortage_resource();
    let mut game = shortage_game(1, false, true);
    let events = ok(&mut game, P0, &Action::Roll);
    assert!(!events.contains(&Event::Shortage(r)));
    assert_eq!(game.hand(P0).unwrap()[r], 1);
    assert_eq!(game.bank().unwrap()[r], 0);
}

#[test]
fn an_empty_bank_pays_a_single_claimant_nothing() {
    let r = shortage_resource();
    let mut game = shortage_game(0, false, true);
    let events = ok(&mut game, P0, &Action::Roll);
    assert!(events.contains(&Event::Shortage(r)));
    assert_eq!(game.hand(P0).unwrap()[r], 0);
    assert_conserved(&game);
}

fn seven(hands: [u32; 3]) -> isles::Game<relvar::InMemoryEngine> {
    let mut s = Scenario::new(SEED, 3).phase(Phase::Roll).next_roll(7);
    for (i, n) in hands.into_iter().enumerate() {
        // Spread the cards over the resources, timber first.
        let mut bundle = Bundle::EMPTY;
        for k in 0..n {
            bundle[Resource::ALL[k as usize % 5]] += 1;
        }
        s = s.hand(PlayerId(i as i64), bundle);
    }
    s.build()
}

#[test]
fn a_seven_makes_big_hands_discard_half() {
    let mut game = seven([8, 9, 7]);
    let events = ok(&mut game, P0, &Action::Roll);
    let st = game.turn_state().unwrap();
    assert_eq!(st.phase, Phase::Discard);
    assert!(st.rolled);
    let due = BTreeMap::from([(P0, 4), (P1, 4)]);
    assert_eq!(game.discards_due().unwrap(), due);
    assert!(events.contains(&Event::MustDiscard(vec![(P0, 4), (P1, 4)])));
    assert_eq!(game.awaiting().unwrap(), vec![P0, P1]);
    // Nobody collects on a 7.
    assert_eq!(
        hands(&game).iter().map(Bundle::total).collect::<Vec<_>>(),
        [8, 9, 7]
    );
}

#[test]
fn odd_hands_round_the_discard_down() {
    let mut game = seven([15, 0, 0]);
    ok(&mut game, P0, &Action::Roll);
    assert_eq!(game.discards_due().unwrap(), BTreeMap::from([(P0, 7)]));
}

#[test]
fn discards_are_exact_and_from_the_hand() {
    let mut game = seven([8, 9, 7]);
    ok(&mut game, P0, &Action::Roll);
    // Too few, too many, cards not held.
    for bundle in [
        b(&[(Resource::Timber, 2), (Resource::Clay, 1)]),
        b(&[
            (Resource::Timber, 2),
            (Resource::Clay, 2),
            (Resource::Salt, 1),
        ]),
        Bundle::of(Resource::Copper, 4),
    ] {
        refused(&mut game, P1, &Action::Discard(bundle));
    }
    // A player who owes nothing may not discard.
    let err = refused(
        &mut game,
        P2,
        &Action::Discard(Bundle::of(Resource::Timber, 1)),
    );
    assert!(matches!(err, GameError::NotYourMove(PlayerId(2))), "{err}");
    assert_eq!(game.legal_actions(P2).unwrap(), [] as [isles::Action; 0]);
    // Nor may anyone do anything else meanwhile.
    for a in [Action::EndTurn, Action::Roll, Action::BuyCharter] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
    let err = refused(
        &mut game,
        P0,
        &Action::MoveStorm {
            tile: TileId(0),
            victim: None,
        },
    );
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
}

#[test]
fn every_listed_discard_is_exact() {
    let mut game = seven([8, 9, 7]);
    ok(&mut game, P0, &Action::Roll);
    for p in [P0, P1] {
        let hand = game.hand(p).unwrap();
        let actions = game.legal_actions(p).unwrap();
        assert_ne!(actions, [] as [isles::Action; 0]);
        let distinct: BTreeSet<_> = actions.iter().map(|a| format!("{a:?}")).collect();
        assert_eq!(distinct.len(), actions.len());
        for a in actions {
            let Action::Discard(d) = a else {
                panic!("{a:?}")
            };
            assert_eq!(d.total(), 4);
            assert!(hand.covers(&d));
        }
    }
}

#[test]
fn discards_lead_to_the_storm_and_then_the_main_phase() {
    let mut game = seven([8, 9, 7]);
    ok(&mut game, P0, &Action::Roll);
    let d1 = game.legal_actions(P1).unwrap()[0].clone();
    let events = ok(&mut game, P1, &d1);
    let Action::Discard(given) = d1 else { panic!() };
    assert!(events.contains(&Event::Discarded {
        player: P1,
        bundle: given
    }));
    assert_eq!(game.turn_state().unwrap().phase, Phase::Discard);
    assert_eq!(game.awaiting().unwrap(), vec![P0]);
    // Player 1 has paid: a second discard is refused.
    refused(&mut game, P1, &d1);
    let d0 = game.legal_actions(P0).unwrap()[0].clone();
    ok(&mut game, P0, &d0);
    assert_eq!(game.turn_state().unwrap().phase, Phase::MoveStorm);
    assert_eq!(game.hand(P0).unwrap().total(), 4);
    assert_eq!(game.hand(P1).unwrap().total(), 5);
    assert_eq!(game.hand(P2).unwrap().total(), 7);
    assert_conserved(&game);
    let mv = game.legal_actions(P0).unwrap()[0].clone();
    ok(&mut game, P0, &mv);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
}

#[test]
fn a_seven_with_small_hands_goes_straight_to_the_storm() {
    let mut game = seven([7, 7, 0]);
    let events = ok(&mut game, P0, &Action::Roll);
    assert_eq!(game.turn_state().unwrap().phase, Phase::MoveStorm);
    assert!(game.discards_due().unwrap().is_empty());
    assert!(!events.iter().any(|e| matches!(e, Event::MustDiscard(_))));
    assert_eq!(game.awaiting().unwrap(), vec![P0]);
}

#[test]
fn the_dice_are_rolled_once_per_turn() {
    let mut game = Scenario::new(SEED, 2)
        .phase(Phase::Roll)
        .hand(P0, plenty(1))
        .build();
    assert_eq!(game.dice().unwrap(), None);
    for a in [Action::EndTurn, Action::BuyCharter] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
    }
    let err = refused(&mut game, P1, &Action::Roll);
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))), "{err}");
    let mut game =
        rules_support::set_state(game, |s| s.rng = isles::rng::Rng::new(rng_for_dice(2, 3)));
    ok(&mut game, P0, &Action::Roll);
    assert_eq!(game.dice().unwrap(), Some((2, 3)));
    let err = refused(&mut game, P0, &Action::Roll);
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
    ok(&mut game, P0, &Action::EndTurn);
    let st = game.turn_state().unwrap();
    assert_eq!(
        (st.phase, st.current, st.turn, st.rolled),
        (Phase::Roll, P1, 6, false)
    );
    assert_eq!(game.dice().unwrap(), None);
}

#[test]
fn turns_pass_round_the_table() {
    let mut game = Scenario::new(SEED, 3)
        .next_roll(4)
        .phase(Phase::Roll)
        .build();
    let mut seen = Vec::new();
    for _ in 0..6 {
        let st = game.turn_state().unwrap();
        seen.push(st.current.0);
        // Avoid 7s so every turn is roll then end.
        game = rules_support::set_state(game, |s| s.rng = isles::rng::Rng::new(rng_for_dice(1, 2)));
        ok(&mut game, st.current, &Action::Roll);
        ok(&mut game, st.current, &Action::EndTurn);
    }
    assert_eq!(seen, [0, 1, 2, 0, 1, 2]);
}
