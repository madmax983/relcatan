//! Turn structure: which moves each phase accepts, who may move, and that
//! a refused move changes nothing.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{
    Action, Bundle, CharterKind, EdgeId, GameError, Phase, PlayerId, Resource, TileId, VertexId,
};
use rules_support::{Geo, P0, P1, P2, Scenario, ok, plenty, refused};

const SEED: u64 = 43;

/// One of every kind of move.
fn every_kind() -> Vec<Action> {
    vec![
        Action::BuildOutpost(VertexId(0)),
        Action::BuildCauseway(EdgeId(0)),
        Action::BuildCitadel(VertexId(0)),
        Action::BuyCharter,
        Action::PlayWarden,
        Action::PlaySurveyor,
        Action::PlayBounty(Resource::Clay, Resource::Salt),
        Action::PlayDecree(Resource::Grain),
        Action::Roll,
        Action::Discard(Bundle::of(Resource::Timber, 4)),
        Action::MoveStorm {
            tile: TileId(5),
            victim: None,
        },
        Action::BankTrade {
            give: Resource::Timber,
            get: Resource::Clay,
        },
        Action::OfferTrade {
            with: P1,
            give: Bundle::of(Resource::Timber, 1),
            get: Bundle::of(Resource::Clay, 1),
        },
        Action::AcceptTrade,
        Action::DeclineTrade,
        Action::EndTurn,
    ]
}

/// Whether the phase accepts this kind of move at all (it may still be
/// refused for another reason).
const fn accepts(phase: Phase, a: &Action) -> bool {
    match phase {
        Phase::SetupOutpost => matches!(a, Action::BuildOutpost(_)),
        Phase::SetupCauseway | Phase::FreeCauseways => matches!(a, Action::BuildCauseway(_)),
        Phase::Roll => matches!(
            a,
            Action::Roll
                | Action::PlayWarden
                | Action::PlaySurveyor
                | Action::PlayBounty(..)
                | Action::PlayDecree(_)
        ),
        Phase::Discard => matches!(a, Action::Discard(_)),
        Phase::MoveStorm => matches!(a, Action::MoveStorm { .. }),
        Phase::Main => !matches!(
            a,
            Action::Roll
                | Action::Discard(_)
                | Action::MoveStorm { .. }
                | Action::AcceptTrade
                | Action::DeclineTrade
        ),
        Phase::Offer => matches!(a, Action::AcceptTrade | Action::DeclineTrade),
        Phase::Over => false,
    }
}

fn in_phase(phase: Phase) -> isles::Game<relvar::InMemoryEngine> {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut s = Scenario::new(SEED, 3)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .hand(P0, plenty(3))
        .hand(P1, plenty(3))
        .held(CharterKind::Warden, P0, 1)
        .phase(phase);
    if phase == Phase::FreeCauseways {
        s.free_causeways = 2;
    }
    if phase == Phase::Discard {
        s.discard_due = vec![(P0, 7), (P1, 7)];
    }
    s.build()
}

#[test]
fn each_phase_refuses_moves_of_other_phases() {
    for phase in [
        Phase::Roll,
        Phase::Main,
        Phase::MoveStorm,
        Phase::FreeCauseways,
        Phase::Discard,
    ] {
        let mut game = in_phase(phase);
        for a in every_kind() {
            if accepts(phase, &a) {
                continue;
            }
            let err = refused(&mut game, P0, &a);
            assert!(
                matches!(err, GameError::WrongPhase { .. }),
                "{phase}: {a:?}: {err}"
            );
        }
    }
}

#[test]
fn every_listed_move_fits_the_phase() {
    for phase in [
        Phase::Roll,
        Phase::Main,
        Phase::MoveStorm,
        Phase::FreeCauseways,
        Phase::Discard,
    ] {
        let game = in_phase(phase);
        let actions = game.legal_actions(P0).unwrap();
        assert!(!actions.is_empty(), "{phase}");
        for a in &actions {
            assert!(accepts(phase, a), "{phase}: {a:?}");
        }
    }
}

#[test]
fn every_listed_move_applies_in_every_phase() {
    for phase in [
        Phase::Roll,
        Phase::Main,
        Phase::MoveStorm,
        Phase::FreeCauseways,
        Phase::Discard,
    ] {
        let count = in_phase(phase).legal_actions(P0).unwrap().len();
        // Discards are many; sample them.
        let step = if phase == Phase::Discard { 37 } else { 1 };
        for i in (0..count).step_by(step) {
            let mut game = in_phase(phase);
            let a = game.legal_actions(P0).unwrap()[i].clone();
            ok(&mut game, P0, &a);
        }
    }
}

#[test]
fn other_players_may_not_move() {
    for phase in [
        Phase::Roll,
        Phase::Main,
        Phase::MoveStorm,
        Phase::FreeCauseways,
    ] {
        let mut game = in_phase(phase);
        for p in [P1, P2, PlayerId(9)] {
            assert_eq!(game.legal_actions(p).unwrap(), [] as [isles::Action; 0]);
            for a in every_kind() {
                let err = refused(&mut game, p, &a);
                assert!(
                    matches!(err, GameError::NotYourMove(q) if q == p),
                    "{phase}: {p} {a:?}: {err}"
                );
            }
        }
    }
}

#[test]
fn during_an_offer_only_its_responder_answers() {
    let mut game = Scenario::new(SEED, 3)
        .hand(P0, plenty(3))
        .hand(P1, plenty(3))
        .offer(
            P1,
            Bundle::of(Resource::Timber, 1),
            Bundle::of(Resource::Clay, 1),
        )
        .build();
    assert_eq!(game.awaiting().unwrap(), vec![P1]);
    for a in every_kind() {
        for p in [P0, P2, PlayerId(9)] {
            let err = refused(&mut game, p, &a);
            assert!(
                matches!(err, GameError::NotYourMove(q) if q == p),
                "{p} {a:?}: {err}"
            );
        }
        if !accepts(Phase::Offer, &a) {
            let err = refused(&mut game, P1, &a);
            assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
        }
    }
    let listed = game.legal_actions(P1).unwrap();
    assert_eq!(listed, vec![Action::AcceptTrade, Action::DeclineTrade]);
    for a in listed {
        let mut copy = Scenario::new(SEED, 3)
            .hand(P0, plenty(3))
            .hand(P1, plenty(3))
            .offer(
                P1,
                Bundle::of(Resource::Timber, 1),
                Bundle::of(Resource::Clay, 1),
            )
            .build();
        ok(&mut copy, P1, &a);
        assert_eq!(copy.turn_state().unwrap().phase, Phase::Main);
    }
}

#[test]
fn during_a_discard_only_those_who_owe_may_move() {
    let mut game = in_phase(Phase::Discard);
    assert_eq!(game.awaiting().unwrap(), vec![P0, P1]);
    let err = refused(&mut game, P2, &Action::Discard(Bundle::EMPTY));
    assert!(matches!(err, GameError::NotYourMove(PlayerId(2))), "{err}");
    // The owing non-current player may discard, and nothing else.
    let err = refused(&mut game, P1, &Action::EndTurn);
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
    let d = game.legal_actions(P1).unwrap()[0].clone();
    ok(&mut game, P1, &d);
    let err = refused(&mut game, P1, &d);
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))), "{err}");
}

#[test]
fn a_whole_turn_in_order() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .hand(P0, plenty(2))
        .phase(Phase::Roll)
        .next_roll(6)
        .build();
    let log_before = game.log(1000).unwrap().len();
    ok(&mut game, P0, &Action::Roll);
    ok(&mut game, P0, &Action::BuildCauseway(geo.edge(c[1], c[2])));
    ok(&mut game, P0, &Action::BuyCharter);
    ok(&mut game, P0, &Action::EndTurn);
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.current, s.turn), (Phase::Roll, P1, 6));
    assert!(game.log(1000).unwrap().len() >= log_before + 4);
    assert_eq!(game.awaiting().unwrap(), vec![P1]);
}

#[test]
fn a_refused_move_leaves_a_saved_game_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let before = {
        let mut game = isles::Game::create(
            relvar::PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 2),
        )
        .unwrap();
        let p = game.awaiting().unwrap()[0];
        let a = game.legal_actions(p).unwrap()[0].clone();
        game.apply(p, &a).unwrap();
        let before = rules_support::snapshot(&game);
        // A causeway nowhere near the fresh outpost, then a move out of turn.
        assert!(game.apply(p, &Action::BuildCauseway(EdgeId(71))).is_err());
        assert!(game.apply(P1, &Action::Roll).is_err());
        assert_eq!(rules_support::snapshot(&game), before);
        before
    };
    let mut game =
        isles::Game::resume(relvar::PersistentEngine::open(dir.path()).unwrap()).unwrap();
    assert_eq!(rules_support::snapshot(&game), before);
    let p = game.awaiting().unwrap()[0];
    let a = game.legal_actions(p).unwrap()[0].clone();
    game.apply(p, &a).unwrap();
}
