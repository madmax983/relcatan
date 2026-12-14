//! Building in the main phase: causeways, outposts and citadels, their
//! costs, placement rules and piece limits.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use std::collections::BTreeSet;

use isles::{Action, BuildingKind, Bundle, EdgeId, Event, GameError, Phase, Piece, VertexId, cost};
use rules_support::{Geo, P0, P1, Scenario, assert_conserved, ok, plenty, points, refused};

const SEED: u64 = 11;

/// Player 0: an outpost on the top corner of the centre hex and causeways
/// clockwise round it to corner 2.
fn ring_start(geo: &Geo) -> ([VertexId; 6], Scenario) {
    let c = geo.centre().corners;
    let s = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .path(geo, P0, &c[0..3]);
    (c, s)
}

#[test]
fn a_causeway_costs_timber_and_clay() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s.hand(P0, plenty(2)).build();
    let e = geo.edge(c[2], c[3]);
    let events = ok(&mut game, P0, &Action::BuildCauseway(e));
    assert!(events.contains(&Event::Built {
        player: P0,
        kind: Piece::Causeway(e)
    }));
    assert_eq!(
        game.hand(P0).unwrap(),
        plenty(2).checked_sub(&cost::CAUSEWAY).unwrap()
    );
    assert_eq!(game.scores().unwrap()[0].causeways, 3);
    assert_conserved(&game);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
}

#[test]
fn a_causeway_needs_the_cards() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let hand = Bundle::from_pairs(&[(isles::Resource::Timber, 3)]);
    let mut game = s.hand(P0, hand).build();
    let e = geo.edge(c[2], c[3]);
    let err = refused(&mut game, P0, &Action::BuildCauseway(e));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::BuildCauseway(_)))
    );
}

#[test]
fn a_causeway_must_join_the_network_and_be_free() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s.hand(P0, plenty(5)).build();
    // Not touching any of player 0's pieces.
    let far = geo.edge(c[3], c[4]);
    let err = refused(&mut game, P0, &Action::BuildCauseway(far));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    // Already built.
    refused(&mut game, P0, &Action::BuildCauseway(geo.edge(c[0], c[1])));
    // No such side.
    refused(&mut game, P0, &Action::BuildCauseway(EdgeId(72)));
    // Every listed spot is an open side at a corner of the network.
    let network: BTreeSet<VertexId> = c[0..3].iter().copied().collect();
    let expected: BTreeSet<EdgeId> = network
        .iter()
        .flat_map(|&v| geo.edges_at(v))
        .filter(|e| ![geo.edge(c[0], c[1]), geo.edge(c[1], c[2])].contains(e))
        .collect();
    assert_eq!(game.causeway_spots(P0).unwrap(), expected);
}

#[test]
fn an_opponent_building_blocks_a_causeway() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    // Player 1 sits on the end of player 0's causeway.
    let mut game = s.outpost(c[2], P1).hand(P0, plenty(5)).build();
    let through = geo.edge(c[2], c[3]);
    let spots = game.causeway_spots(P0).unwrap();
    assert!(!spots.contains(&through));
    for e in geo.edges_at(c[2]) {
        assert!(
            !spots.contains(&e),
            "side {e} leaves through player 1's outpost"
        );
    }
    let err = refused(&mut game, P0, &Action::BuildCauseway(through));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    // Player 1 can build away from their outpost, though player 0's
    // causeway touches it.
    assert!(game.causeway_spots(P1).unwrap().contains(&through));
    // From a corner player 0 still holds, player 0 can go on.
    let side_out = geo
        .edges_at(c[1])
        .into_iter()
        .find(|e| *e != geo.edge(c[0], c[1]) && *e != geo.edge(c[1], c[2]))
        .unwrap();
    assert!(spots.contains(&side_out));
}

#[test]
fn an_outpost_costs_four_cards_and_scores_a_point() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s.hand(P0, plenty(1)).build();
    assert_eq!(points(&game, P0), 1);
    let events = ok(&mut game, P0, &Action::BuildOutpost(c[2]));
    assert!(events.contains(&Event::Built {
        player: P0,
        kind: Piece::Building(BuildingKind::Outpost, c[2])
    }));
    assert_eq!(
        game.hand(P0).unwrap(),
        Bundle::of(isles::Resource::Copper, 1)
    );
    assert_eq!(points(&game, P0), 2);
    assert_conserved(&game);
}

#[test]
fn an_outpost_needs_the_cards() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s
        .hand(P0, cost::OUTPOST.checked_sub(&cost::CAUSEWAY).unwrap())
        .build();
    let err = refused(&mut game, P0, &Action::BuildOutpost(c[2]));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
}

#[test]
fn an_outpost_must_stand_on_an_own_causeway() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s.hand(P0, plenty(3)).build();
    // Free by the distance rule but off the network.
    let err = refused(&mut game, P0, &Action::BuildOutpost(c[3]));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    let err = refused(&mut game, P0, &Action::BuildOutpost(c[4]));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    // On the network but next to player 0's own outpost.
    refused(&mut game, P0, &Action::BuildOutpost(c[1]));
    // Occupied.
    refused(&mut game, P0, &Action::BuildOutpost(c[0]));
    assert_eq!(game.outpost_spots(P0).unwrap(), BTreeSet::from([c[2]]));
}

#[test]
fn an_outpost_may_not_go_on_an_opponents_causeway() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let ring: BTreeSet<VertexId> = c.iter().copied().collect();
    // Player 1 runs two sides outwards from corner 3; the far end is free.
    let out = geo
        .simple_path(c[3], 2, &(&ring - &BTreeSet::from([c[3]])))
        .unwrap();
    let mut game = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .outpost(c[3], P1)
        .path(&geo, P1, &out)
        .hand(P0, plenty(3))
        .build();
    assert!(game.outpost_spots(P1).unwrap().contains(&out[2]));
    assert!(game.setup_outpost_spots().unwrap().contains(&out[2]));
    let err = refused(&mut game, P0, &Action::BuildOutpost(out[2]));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
}

/// Player 0 with `outposts` extra outposts and `citadels` citadels spread
/// round the island, plus the ring start (one more outpost, a spot at c[2]).
fn crowded(geo: &Geo, extra_outposts: usize, citadels: usize) -> (VertexId, Scenario) {
    let (c, mut s) = ring_start(geo);
    let avoid: BTreeSet<VertexId> = c[0..4].iter().copied().collect();
    let spots = geo.spread(extra_outposts + citadels, &avoid);
    for (i, v) in spots.into_iter().enumerate() {
        s = if i < extra_outposts {
            s.outpost(v, P0)
        } else {
            s.citadel(v, P0)
        };
    }
    (c[2], s)
}

#[test]
fn five_outposts_is_the_limit() {
    let geo = Geo::new(SEED);
    let (spot, s) = crowded(&geo, 4, 0);
    let mut game = s.hand(P0, plenty(4)).build();
    assert_eq!(game.scores().unwrap()[0].outposts, 5);
    let err = refused(&mut game, P0, &Action::BuildOutpost(spot));
    assert!(matches!(err, GameError::NoPiecesLeft("outpost")), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .contains(&Action::BuildOutpost(spot))
    );
}

#[test]
fn four_outposts_leave_room_for_a_fifth() {
    let geo = Geo::new(SEED);
    let (spot, s) = crowded(&geo, 3, 0);
    let mut game = s.hand(P0, plenty(4)).build();
    assert!(
        game.legal_actions(P0)
            .unwrap()
            .contains(&Action::BuildOutpost(spot))
    );
    ok(&mut game, P0, &Action::BuildOutpost(spot));
    assert_eq!(game.scores().unwrap()[0].outposts, 5);
}

#[test]
fn a_citadel_upgrade_frees_an_outpost_piece() {
    let geo = Geo::new(SEED);
    let (spot, s) = crowded(&geo, 4, 0);
    let c = geo.centre().corners;
    let mut game = s.hand(P0, plenty(6)).build();
    let before = points(&game, P0);
    let events = ok(&mut game, P0, &Action::BuildCitadel(c[0]));
    assert!(events.contains(&Event::Built {
        player: P0,
        kind: Piece::Building(BuildingKind::Citadel, c[0])
    }));
    assert_eq!(points(&game, P0), before + 1);
    assert_eq!(
        game.hand(P0).unwrap(),
        plenty(6).checked_sub(&cost::CITADEL).unwrap()
    );
    let score = game.scores().unwrap()[0];
    assert_eq!((score.outposts, score.citadels), (4, 1));
    ok(&mut game, P0, &Action::BuildOutpost(spot));
    assert_eq!(points(&game, P0), before + 2);
    assert_conserved(&game);
}

#[test]
fn four_citadels_is_the_limit() {
    let geo = Geo::new(SEED);
    let (_, s) = crowded(&geo, 0, 4);
    let c = geo.centre().corners;
    let mut game = s.hand(P0, plenty(6)).build();
    let err = refused(&mut game, P0, &Action::BuildCitadel(c[0]));
    assert!(matches!(err, GameError::NoPiecesLeft("citadel")), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::BuildCitadel(_)))
    );
}

#[test]
fn a_citadel_needs_an_own_outpost_and_the_cards() {
    let geo = Geo::new(SEED);
    let (_, s) = crowded(&geo, 0, 1);
    let c = geo.centre().corners;
    let citadel = s.buildings[1].0;
    let mut game = s.outpost(c[3], P1).hand(P0, plenty(6)).build();
    // Empty corner, an opponent's outpost, an own citadel.
    for v in [c[5], c[3], citadel] {
        let err = refused(&mut game, P0, &Action::BuildCitadel(v));
        assert!(matches!(err, GameError::IllegalPlacement(_)), "{v}: {err}");
    }
    let mut poor = rules_support::Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .hand(
            P0,
            Bundle::from_pairs(&[(isles::Resource::Grain, 2), (isles::Resource::Copper, 2)]),
        )
        .build();
    let err = refused(&mut poor, P0, &Action::BuildCitadel(c[0]));
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
}

#[test]
fn fifteen_causeways_is_the_limit() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    // A tree of 15 sides grown breadth-first from corner 0.
    let mut reached = vec![c[0]];
    let mut edges: Vec<EdgeId> = Vec::new();
    let mut i = 0;
    while edges.len() < 15 {
        let at = reached[i];
        for w in geo.neighbors(at) {
            if edges.len() < 15 && !reached.contains(&w) {
                reached.push(w);
                edges.push(geo.edge(at, w));
            }
        }
        i += 1;
    }
    let mut s = Scenario::new(SEED, 2).outpost(c[0], P0).hand(P0, plenty(4));
    for &e in &edges {
        s = s.causeway(e, P0);
    }
    let mut game = s.build();
    let open = *game.causeway_spots(P0).unwrap().iter().next().unwrap();
    let err = refused(&mut game, P0, &Action::BuildCauseway(open));
    assert!(matches!(err, GameError::NoPiecesLeft("causeway")), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::BuildCauseway(_)))
    );
}

#[test]
fn building_waits_for_the_main_phase() {
    let geo = Geo::new(SEED);
    let (c, s) = ring_start(&geo);
    let mut game = s.hand(P0, plenty(5)).phase(Phase::Roll).build();
    for a in [
        Action::BuildCauseway(geo.edge(c[2], c[3])),
        Action::BuildOutpost(c[2]),
        Action::BuildCitadel(c[0]),
        Action::BuyCharter,
        Action::EndTurn,
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
}

#[test]
fn main_phase_lists_only_affordable_builds() {
    let geo = Geo::new(SEED);
    let (_, s) = ring_start(&geo);
    let game = s.hand(P0, Bundle::EMPTY).build();
    assert_eq!(game.legal_actions(P0).unwrap(), vec![Action::EndTurn]);
    let geo = Geo::new(SEED);
    let (_, s) = ring_start(&geo);
    let game = s.hand(P0, plenty(4)).build();
    let actions = game.legal_actions(P0).unwrap();
    for wanted in [
        |a: &Action| matches!(a, Action::BuildCauseway(_)),
        |a: &Action| matches!(a, Action::BuildOutpost(_)),
        |a: &Action| matches!(a, Action::BuildCitadel(_)),
        |a: &Action| matches!(a, Action::BuyCharter),
        |a: &Action| matches!(a, Action::BankTrade { .. }),
    ] {
        assert!(actions.iter().any(wanted), "{actions:?}");
    }
    assert_eq!(actions.last(), Some(&Action::EndTurn));
}
