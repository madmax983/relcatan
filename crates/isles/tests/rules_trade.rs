//! Trading: with the bank at 4:1, 3:1 and 2:1, and between players.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Bundle, Event, GameError, Phase, PlayerId, Resource};
use rules_support::{Geo, P0, P1, P2, Scenario, assert_conserved, b, ok, refused};

const SEED: u64 = 31;

const fn trade(give: Resource, get: Resource) -> Action {
    Action::BankTrade { give, get }
}

fn rates(game: &isles::Game<relvar::InMemoryEngine>, p: PlayerId) -> [u32; 5] {
    Resource::ALL.map(|r| game.trade_rate(p, r).unwrap())
}

#[test]
fn without_a_harbor_the_bank_takes_four() {
    let geo = Geo::new(SEED);
    let mut game = Scenario::new(SEED, 2)
        .outpost(geo.centre().corners[0], P0)
        .hand(P0, Bundle::of(Resource::Timber, 5))
        .build();
    assert_eq!(rates(&game, P0), [4; 5]);
    let events = ok(&mut game, P0, &trade(Resource::Timber, Resource::Copper));
    assert!(events.contains(&Event::Transferred {
        to: None,
        from: Some(P0),
        bundle: Bundle::of(Resource::Timber, 4)
    }));
    assert_eq!(
        game.hand(P0).unwrap(),
        b(&[(Resource::Timber, 1), (Resource::Copper, 1)])
    );
    assert_conserved(&game);
    let err = refused(&mut game, P0, &trade(Resource::Timber, Resource::Copper));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
}

#[test]
fn a_generic_harbor_takes_three() {
    let geo = Geo::new(SEED);
    let v = geo.any_harbor_corners()[0];
    let mut game = Scenario::new(SEED, 2)
        .outpost(v, P0)
        .hand(P0, Bundle::of(Resource::Salt, 3))
        .build();
    assert_eq!(rates(&game, P0), [3; 5]);
    // Player 1 has no harbor.
    assert_eq!(rates(&game, P1), [4; 5]);
    ok(&mut game, P0, &trade(Resource::Salt, Resource::Grain));
    assert_eq!(game.hand(P0).unwrap(), Bundle::of(Resource::Grain, 1));
}

#[test]
fn a_special_harbor_takes_two_of_its_resource_only() {
    let geo = Geo::new(SEED);
    let v = geo.special_harbor_corners(Resource::Clay)[1];
    let mut game = Scenario::new(SEED, 2)
        .citadel(v, P0)
        .hand(P0, b(&[(Resource::Clay, 2), (Resource::Grain, 3)]))
        .build();
    assert_eq!(rates(&game, P0), [4, 2, 4, 4, 4]);
    let err = refused(&mut game, P0, &trade(Resource::Grain, Resource::Clay));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    ok(&mut game, P0, &trade(Resource::Clay, Resource::Copper));
    assert_eq!(
        game.hand(P0).unwrap(),
        b(&[(Resource::Grain, 3), (Resource::Copper, 1)])
    );
}

#[test]
fn the_best_harbor_wins() {
    let geo = Geo::new(SEED);
    let any = geo.any_harbor_corners();
    let salt = geo.special_harbor_corners(Resource::Salt);
    let game = Scenario::new(SEED, 2)
        .outpost(any[0], P0)
        .outpost(salt[0], P0)
        .build();
    assert_eq!(rates(&game, P0), [3, 3, 2, 3, 3]);
}

#[test]
fn a_bank_trade_needs_two_resources_and_a_stocked_bank() {
    let geo = Geo::new(SEED);
    let mut game = Scenario::new(SEED, 3)
        .outpost(geo.centre().corners[0], P0)
        .hand(P0, Bundle::of(Resource::Timber, 8))
        .hand(P1, Bundle::of(Resource::Copper, 19))
        .build();
    let err = refused(&mut game, P0, &trade(Resource::Timber, Resource::Timber));
    assert!(matches!(err, GameError::IllegalMove(_)), "{err}");
    let err = refused(&mut game, P0, &trade(Resource::Timber, Resource::Copper));
    assert!(matches!(err, GameError::BankShort(_)), "{err}");
    let listed = game.legal_actions(P0).unwrap();
    let trades: Vec<Action> = listed
        .into_iter()
        .filter(|a| matches!(a, Action::BankTrade { .. }))
        .collect();
    assert_eq!(
        trades,
        vec![
            trade(Resource::Timber, Resource::Clay),
            trade(Resource::Timber, Resource::Salt),
            trade(Resource::Timber, Resource::Grain),
        ]
    );
}

#[test]
fn bank_trades_wait_for_the_main_phase() {
    let mut game = Scenario::new(SEED, 2)
        .phase(Phase::Roll)
        .hand(P0, Bundle::of(Resource::Timber, 4))
        .build();
    let err = refused(&mut game, P0, &trade(Resource::Timber, Resource::Clay));
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
}

// ---- between players -----------------------------------------------------------

const fn swap(with: PlayerId, give: Bundle, get: Bundle) -> Action {
    Action::PlayerTrade { with, give, get }
}

fn traders() -> isles::Game<relvar::InMemoryEngine> {
    Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 2), (Resource::Clay, 1)]))
        .hand(P1, b(&[(Resource::Grain, 3)]))
        .build()
}

#[test]
fn players_swap_cards() {
    let mut game = traders();
    let give = b(&[(Resource::Timber, 2)]);
    let get = b(&[(Resource::Grain, 1)]);
    let events = ok(&mut game, P0, &swap(P1, give, get));
    assert!(events.contains(&Event::Transferred {
        to: Some(P1),
        from: Some(P0),
        bundle: give
    }));
    assert!(events.contains(&Event::Transferred {
        to: Some(P0),
        from: Some(P1),
        bundle: get
    }));
    assert_eq!(
        game.hand(P0).unwrap(),
        b(&[(Resource::Clay, 1), (Resource::Grain, 1)])
    );
    assert_eq!(
        game.hand(P1).unwrap(),
        b(&[(Resource::Timber, 2), (Resource::Grain, 2)])
    );
    assert_conserved(&game);
    // Trades may repeat within the turn.
    ok(
        &mut game,
        P0,
        &swap(
            P1,
            Bundle::of(Resource::Clay, 1),
            Bundle::of(Resource::Grain, 2),
        ),
    );
}

#[test]
fn bad_player_trades_are_refused() {
    let mut game = traders();
    let t1 = Bundle::of(Resource::Timber, 1);
    let g1 = Bundle::of(Resource::Grain, 1);
    for (a, why) in [
        (swap(P0, t1, g1), "with yourself"),
        (swap(PlayerId(3), t1, g1), "with nobody"),
        (swap(P1, Bundle::EMPTY, g1), "giving nothing"),
        (swap(P1, t1, Bundle::EMPTY), "getting nothing"),
        (
            swap(P1, b(&[(Resource::Timber, 1), (Resource::Grain, 1)]), g1),
            "grain both ways",
        ),
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::IllegalMove(_)), "{why}: {err}");
    }
    // The proposer or the partner lacks the cards.
    let err = refused(
        &mut game,
        P0,
        &swap(P1, Bundle::of(Resource::Timber, 3), g1),
    );
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    let err = refused(&mut game, P0, &swap(P1, t1, Bundle::of(Resource::Grain, 4)));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    let err = refused(&mut game, P0, &swap(P2, t1, g1));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
}

#[test]
fn player_trades_are_main_phase_moves_of_the_current_player() {
    let mut game = traders();
    let t1 = Bundle::of(Resource::Timber, 1);
    let g1 = Bundle::of(Resource::Grain, 1);
    let err = refused(&mut game, P1, &swap(P0, g1, t1));
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))), "{err}");
    let mut s = Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 2)]))
        .hand(P1, b(&[(Resource::Grain, 3)]));
    s = s.phase(Phase::Roll);
    let mut game = s.build();
    let err = refused(&mut game, P0, &swap(P1, t1, g1));
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
}

#[test]
fn player_trades_are_never_listed() {
    let game = traders();
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::PlayerTrade { .. }))
    );
}
