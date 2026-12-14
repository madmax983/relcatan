//! Moving the storm and raiding.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use std::collections::BTreeSet;

use isles::{Action, Bundle, Event, GameError, Phase, PlayerId, Resource, TileId};
use rules_support::{Geo, P0, P1, P2, Scenario, assert_conserved, b, ok, refused};

const SEED: u64 = 23;
const START: TileId = TileId(0);

const fn mv(tile: TileId, victim: Option<PlayerId>) -> Action {
    Action::MoveStorm { tile, victim }
}

/// Everyone has an outpost on the centre hex; the storm is on hex 0.
fn at_centre(hands: [Bundle; 3]) -> (TileId, isles::Game<relvar::InMemoryEngine>) {
    let geo = Geo::new(SEED);
    let centre = geo.centre();
    let c = centre.corners;
    let [h0, h1, h2] = hands;
    let game = Scenario::new(SEED, 3)
        .phase(Phase::MoveStorm)
        .storm(START)
        .outpost(c[0], P0)
        .outpost(c[2], P1)
        .outpost(c[4], P2)
        .hand(P0, h0)
        .hand(P1, h1)
        .hand(P2, h2)
        .build();
    (centre.id, game)
}

#[test]
fn the_storm_must_move() {
    let (_, mut game) = at_centre([Bundle::EMPTY; 3]);
    let err = refused(&mut game, P0, &mv(START, None));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    for t in [TileId(19), TileId(-1)] {
        let err = refused(&mut game, P0, &mv(t, None));
        assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    }
    let tiles: BTreeSet<TileId> = game
        .legal_actions(P0)
        .unwrap()
        .into_iter()
        .map(|a| match a {
            Action::MoveStorm { tile, .. } => tile,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(tiles.len(), 18);
    assert!(!tiles.contains(&START));
}

#[test]
fn a_raid_is_required_when_someone_there_has_cards() {
    let (centre, mut game) = at_centre([
        Bundle::EMPTY,
        Bundle::of(Resource::Copper, 1),
        Bundle::EMPTY,
    ]);
    let err = refused(&mut game, P0, &mv(centre, None));
    assert!(matches!(err, GameError::IllegalMove(_)), "{err}");
    // Player 2 is there but has no cards; player 0 cannot raid themselves.
    refused(&mut game, P0, &mv(centre, Some(P2)));
    refused(&mut game, P0, &mv(centre, Some(P0)));
    refused(&mut game, P0, &mv(centre, Some(PlayerId(7))));
    let listed: Vec<Action> = game
        .legal_actions(P0)
        .unwrap()
        .into_iter()
        .filter(|a| matches!(a, Action::MoveStorm { tile, .. } if *tile == centre))
        .collect();
    assert_eq!(listed, vec![mv(centre, Some(P1))]);
}

#[test]
fn a_raid_takes_one_card_from_the_victim() {
    let (centre, mut game) = at_centre([
        Bundle::EMPTY,
        Bundle::of(Resource::Copper, 1),
        Bundle::EMPTY,
    ]);
    let events = ok(&mut game, P0, &mv(centre, Some(P1)));
    assert!(events.contains(&Event::StormMoved(centre)));
    assert!(events.contains(&Event::Raided {
        thief: P0,
        victim: P1,
        resource: Resource::Copper
    }));
    assert_eq!(game.storm().unwrap(), centre);
    assert_eq!(game.hand(P0).unwrap(), Bundle::of(Resource::Copper, 1));
    assert_eq!(game.hand(P1).unwrap(), Bundle::EMPTY);
    assert_conserved(&game);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
}

#[test]
fn a_raid_takes_a_card_the_victim_held() {
    let victim_hand = b(&[(Resource::Clay, 2), (Resource::Grain, 3)]);
    for seed_offset in 0..8 {
        let (centre, game) = at_centre([Bundle::EMPTY, victim_hand, Bundle::EMPTY]);
        let mut game = rules_support::set_state(game, |s| {
            s.rng = isles::rng::Rng::new(seed_offset);
        });
        let events = ok(&mut game, P0, &mv(centre, Some(P1)));
        let taken = events
            .iter()
            .find_map(|e| match e {
                Event::Raided { resource, .. } => Some(*resource),
                _ => None,
            })
            .unwrap();
        assert!(victim_hand[taken] > 0);
        assert_eq!(game.hand(P0).unwrap(), Bundle::of(taken, 1));
        assert_eq!(
            game.hand(P1).unwrap(),
            victim_hand.checked_sub(&Bundle::of(taken, 1)).unwrap()
        );
    }
}

#[test]
fn either_eligible_player_may_be_raided() {
    let (centre, mut game) = at_centre([
        Bundle::EMPTY,
        Bundle::of(Resource::Salt, 2),
        Bundle::of(Resource::Timber, 1),
    ]);
    let victims: Vec<Action> = game
        .legal_actions(P0)
        .unwrap()
        .into_iter()
        .filter(|a| matches!(a, Action::MoveStorm { tile, .. } if *tile == centre))
        .collect();
    assert_eq!(victims, vec![mv(centre, Some(P1)), mv(centre, Some(P2))]);
    ok(&mut game, P0, &mv(centre, Some(P2)));
    assert_eq!(game.hand(P0).unwrap(), Bundle::of(Resource::Timber, 1));
    assert_eq!(game.hand(P1).unwrap(), Bundle::of(Resource::Salt, 2));
}

#[test]
fn no_raid_when_nobody_there_has_cards() {
    // Only the mover has cards; the others are there with empty hands.
    let (centre, mut game) =
        at_centre([Bundle::of(Resource::Clay, 3), Bundle::EMPTY, Bundle::EMPTY]);
    assert!(game.legal_actions(P0).unwrap().contains(&mv(centre, None)));
    refused(&mut game, P0, &mv(centre, Some(P1)));
    let events = ok(&mut game, P0, &mv(centre, None));
    assert!(!events.iter().any(|e| matches!(e, Event::Raided { .. })));
    assert_eq!(game.hand(P0).unwrap(), Bundle::of(Resource::Clay, 3));
}

#[test]
fn an_empty_hex_needs_no_victim() {
    let geo = Geo::new(SEED);
    let (centre, mut game) = at_centre([Bundle::EMPTY, plenty1(), plenty1()]);
    let occupied: BTreeSet<TileId> = [P0, P1, P2]
        .iter()
        .flat_map(|&p| {
            game.buildings_of(p, isles::BuildingKind::Outpost)
                .unwrap()
                .into_iter()
                .flat_map(|v| {
                    geo.hexes_at(v)
                        .into_iter()
                        .map(|h| h.id)
                        .collect::<Vec<_>>()
                })
        })
        .collect();
    let empty = (0..19)
        .map(TileId)
        .find(|t| !occupied.contains(t) && *t != START)
        .unwrap();
    assert_ne!(empty, centre);
    refused(&mut game, P0, &mv(empty, Some(P1)));
    ok(&mut game, P0, &mv(empty, None));
    assert_eq!(game.storm().unwrap(), empty);
}

const fn plenty1() -> Bundle {
    Bundle([1; 5])
}

#[test]
fn only_the_current_player_moves_the_storm_and_only_then() {
    let (centre, mut game) = at_centre([Bundle::EMPTY; 3]);
    let err = refused(&mut game, P1, &mv(centre, None));
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))), "{err}");
    for a in [Action::EndTurn, Action::Roll, Action::BuyCharter] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
    ok(&mut game, P0, &mv(centre, None));
    let err = refused(&mut game, P0, &mv(START, None));
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
}

#[test]
fn the_storm_may_return_to_the_dunes() {
    let geo = Geo::new(SEED);
    let dunes = geo.dunes();
    let mut game = Scenario::new(SEED, 2)
        .phase(Phase::MoveStorm)
        .storm(if dunes == START { TileId(1) } else { START })
        .build();
    ok(&mut game, P0, &mv(dunes, None));
    assert_eq!(game.storm().unwrap(), dunes);
}
