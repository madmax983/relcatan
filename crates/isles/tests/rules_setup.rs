//! Setup: snake order, free outposts and causeways, the distance rule and
//! the second outpost's starting resources.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Bundle, EdgeId, Event, GameError, Phase, PlayerId, VertexId};
use rules_support::{Geo, P0, P1, first_legal, hands, new_game, ok, play_setup, refused};

#[test]
fn seats_place_in_snake_order() {
    for players in 2..=4 {
        let mut game = new_game(3, players);
        let mut order = Vec::new();
        while game.turn_state().unwrap().phase != Phase::Roll {
            let s = game.turn_state().unwrap();
            assert_eq!(game.awaiting().unwrap(), vec![s.current]);
            if s.phase == Phase::SetupOutpost {
                order.push(s.current.0);
            }
            let (p, a) = first_legal(&game);
            ok(&mut game, p, &a);
        }
        let forward: Vec<i64> = (0..players as i64).collect();
        let expected: Vec<i64> = forward
            .iter()
            .copied()
            .chain(forward.iter().rev().copied())
            .collect();
        assert_eq!(order, expected, "{players} players");
        let s = game.turn_state().unwrap();
        assert_eq!((s.turn, s.current, s.rolled), (1, P0, false));
        assert_eq!(s.setup_step, 2 * players as u32);
    }
}

#[test]
fn each_outpost_is_followed_by_its_causeway() {
    let mut game = new_game(4, 2);
    let (p, a) = first_legal(&game);
    assert!(matches!(a, Action::BuildOutpost(_)));
    ok(&mut game, p, &a);
    assert_eq!(game.turn_state().unwrap().phase, Phase::SetupCauseway);
    // Still the same seat: the causeway comes before the next seat's outpost.
    assert_eq!(game.awaiting().unwrap(), vec![p]);
    let (q, c) = first_legal(&game);
    assert_eq!(q, p);
    assert!(matches!(c, Action::BuildCauseway(_)));
}

#[test]
fn only_the_second_outpost_collects_starting_resources() {
    let seed = 8;
    let geo = Geo::new(seed);
    let mut game = new_game(seed, 3);
    let mut second: Vec<(PlayerId, VertexId)> = Vec::new();
    while game.turn_state().unwrap().phase != Phase::Roll {
        let s = game.turn_state().unwrap();
        let (p, a) = first_legal(&game);
        let events = ok(&mut game, p, &a);
        if let Action::BuildOutpost(v) = a {
            let starting = events.iter().find_map(|e| match e {
                Event::StartingResources { player, bundle } => Some((*player, *bundle)),
                _ => None,
            });
            if s.setup_step < 3 {
                assert_eq!(starting, None, "first-round outposts collect nothing");
                assert!(hands(&game).iter().all(Bundle::is_empty));
            } else {
                assert_eq!(starting, Some((p, geo.starting_bundle(v))));
                assert_eq!(game.starting_bundle(v).unwrap(), geo.starting_bundle(v));
                second.push((p, v));
            }
        }
    }
    let mut paid = Bundle::EMPTY;
    for (p, v) in second {
        assert_eq!(game.hand(p).unwrap(), geo.starting_bundle(v));
        paid = paid.checked_add(&geo.starting_bundle(v)).unwrap();
    }
    assert_eq!(
        game.bank().unwrap().checked_add(&paid).unwrap(),
        Bundle([19; 5])
    );
}

#[test]
fn outposts_next_to_the_dunes_collect_nothing_from_them() {
    let geo = Geo::new(1);
    let dunes = geo.hex(geo.dunes());
    for &v in &dunes.corners {
        let bundle = geo.starting_bundle(v);
        let producing = geo
            .hexes_at(v)
            .iter()
            .filter(|h| h.terrain.resource().is_some())
            .count();
        assert_eq!(bundle.total() as usize, producing);
    }
}

#[test]
fn setup_causeway_must_touch_the_fresh_outpost() {
    let seed = 5;
    let geo = Geo::new(seed);
    let mut game = new_game(seed, 2);
    // Round one, both seats, and seat 1's second outpost.
    let mut first_outpost = None;
    for _ in 0..5 {
        let (p, a) = first_legal(&game);
        if let (PlayerId(1), Action::BuildOutpost(v)) = (p, &a)
            && first_outpost.is_none()
        {
            first_outpost = Some(*v);
        }
        ok(&mut game, p, &a);
    }
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.current), (Phase::SetupCauseway, P1));
    let old = first_outpost.unwrap();
    let fresh = game
        .buildings_of(P1, isles::BuildingKind::Outpost)
        .unwrap()
        .into_iter()
        .find(|&v| v != old)
        .unwrap();
    let spots = game.setup_causeway_spots(P1).unwrap();
    assert_eq!(spots, geo.edges_at(fresh));
    assert_eq!(
        game.legal_actions(P1).unwrap(),
        spots
            .iter()
            .map(|&e| Action::BuildCauseway(e))
            .collect::<Vec<_>>()
    );
    // A free side at the first outpost is refused...
    let at_old = geo
        .edges_at(old)
        .into_iter()
        .find(|e| {
            !game
                .database()
                .query("CAUSEWAY")
                .unwrap()
                .tuples()
                .any(|t| t.get_typed::<i64>("edge_id") == Some(e.0))
        })
        .unwrap();
    let err = refused(&mut game, P1, &Action::BuildCauseway(at_old));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    // ...as is a side far away, and a side that does not exist.
    let far = (0..72)
        .map(EdgeId)
        .find(|e| {
            let (a, b) = geo.ends(*e);
            ![a, b].contains(&fresh) && ![a, b].contains(&old)
        })
        .unwrap();
    refused(&mut game, P1, &Action::BuildCauseway(far));
    refused(&mut game, P1, &Action::BuildCauseway(EdgeId(999)));
    // Any side at the fresh outpost works.
    let e = *spots.iter().next().unwrap();
    ok(&mut game, P1, &Action::BuildCauseway(e));
    assert_eq!(game.turn_state().unwrap().current, P0);
}

#[test]
fn setup_respects_the_distance_rule() {
    let seed = 2;
    let geo = Geo::new(seed);
    let mut game = new_game(seed, 2);
    assert_eq!(game.setup_outpost_spots().unwrap().len(), 54);
    let v = geo.centre().corners[0];
    ok(&mut game, P0, &Action::BuildOutpost(v));
    let e = geo.edges_at(v).into_iter().next().unwrap();
    ok(&mut game, P0, &Action::BuildCauseway(e));
    let spots = game.setup_outpost_spots().unwrap();
    assert!(!spots.contains(&v));
    for w in geo.neighbors(v) {
        assert!(!spots.contains(&w));
        let err = refused(&mut game, P1, &Action::BuildOutpost(w));
        assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    }
    assert_eq!(spots.len(), 54 - 1 - geo.neighbors(v).len());
    refused(&mut game, P1, &Action::BuildOutpost(v));
    refused(&mut game, P1, &Action::BuildOutpost(VertexId(54)));
    refused(&mut game, P1, &Action::BuildOutpost(VertexId(-1)));
    // Two corners away is fine, even on the end of an opponent's causeway.
    let (a, b) = geo.ends(e);
    let end = if a == v { b } else { a };
    let two_away = geo.neighbors(end).into_iter().find(|&w| w != v).unwrap();
    ok(&mut game, P1, &Action::BuildOutpost(two_away));
}

#[test]
fn setup_refuses_other_moves_and_other_seats() {
    let mut game = new_game(6, 3);
    for a in [
        Action::Roll,
        Action::EndTurn,
        Action::BuyCharter,
        Action::BuildCauseway(EdgeId(0)),
        Action::BuildCitadel(VertexId(0)),
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
    let err = refused(&mut game, P1, &Action::BuildOutpost(VertexId(0)));
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))));
    assert_eq!(game.legal_actions(P1).unwrap(), [] as [isles::Action; 0]);
    ok(&mut game, P0, &Action::BuildOutpost(VertexId(0)));
    for a in [Action::BuildOutpost(VertexId(20)), Action::Roll] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
}

#[test]
fn setup_grants_no_awards_and_ends_in_the_roll_phase() {
    let mut game = new_game(9, 4);
    play_setup(&mut game);
    assert!(game.awards().unwrap().is_empty());
    assert_eq!(game.winner().unwrap(), None);
    for s in game.scores().unwrap() {
        assert_eq!((s.outposts, s.causeways, s.total_points()), (2, 2, 2));
    }
    assert_eq!(game.legal_actions(P0).unwrap()[0], Action::Roll);
}
