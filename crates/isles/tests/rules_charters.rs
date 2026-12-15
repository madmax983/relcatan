//! Charters: buying, the one-per-turn and not-the-turn-bought rules, and
//! what each kind does.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use std::collections::BTreeSet;

use isles::{
    Action, Bundle, CharterKind, EdgeId, Event, GameError, Phase, PlayerId, Resource, TileId,
    VertexId, cost,
};
use rules_support::{Geo, P0, P1, P2, Scenario, assert_conserved, b, ok, plenty, refused};

const SEED: u64 = 29;

fn base() -> Scenario {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    Scenario::new(SEED, 3)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
}

fn kinds_held(game: &isles::Game<relvar::InMemoryEngine>, p: PlayerId) -> Vec<(CharterKind, u32)> {
    game.charters_held(p)
        .unwrap()
        .into_iter()
        .map(|(_, k, t)| (k, t))
        .collect()
}

// ---- buying -------------------------------------------------------------------

#[test]
fn buying_takes_the_top_card_for_salt_grain_and_copper() {
    let mut game = base().top(CharterKind::Bounty).hand(P0, plenty(1)).build();
    let deck = game.deck_size().unwrap();
    let events = ok(&mut game, P0, &Action::BuyCharter);
    assert!(events.contains(&Event::CharterBought {
        player: P0,
        kind: CharterKind::Bounty
    }));
    assert_eq!(game.deck_size().unwrap(), deck - 1);
    assert_eq!(kinds_held(&game, P0), vec![(CharterKind::Bounty, 5)]);
    assert_eq!(
        game.hand(P0).unwrap(),
        plenty(1).checked_sub(&cost::CHARTER).unwrap()
    );
    assert_eq!(game.scores().unwrap()[0].charters, 1);
    assert_conserved(&game);
}

#[test]
fn buying_needs_the_cards() {
    let mut game = base()
        .hand(P0, b(&[(Resource::Salt, 1), (Resource::Grain, 1)]))
        .build();
    let err = refused(&mut game, P0, &Action::BuyCharter);
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .contains(&Action::BuyCharter)
    );
}

#[test]
fn an_empty_deck_sells_nothing() {
    let mut s = base().hand(P0, plenty(2));
    s.deck_empty = true;
    let mut game = s.build();
    assert_eq!(game.deck_size().unwrap(), 0);
    let err = refused(&mut game, P0, &Action::BuyCharter);
    assert!(matches!(err, GameError::IllegalMove(_)), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .contains(&Action::BuyCharter)
    );
}

#[test]
fn a_charter_cannot_be_played_the_turn_it_is_bought() {
    let mut game = base().top(CharterKind::Warden).hand(P0, plenty(1)).build();
    ok(&mut game, P0, &Action::BuyCharter);
    let err = refused(&mut game, P0, &Action::PlayWarden);
    assert!(matches!(err, GameError::IllegalMove(_)), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .contains(&Action::PlayWarden)
    );
}

#[test]
fn a_charter_bought_last_turn_can_be_played() {
    let game = base().held(CharterKind::Warden, P0, 4).build();
    assert!(
        game.legal_actions(P0)
            .unwrap()
            .contains(&Action::PlayWarden)
    );
}

#[test]
fn a_charter_that_is_not_held_cannot_be_played() {
    let mut game = base().held(CharterKind::Warden, P1, 1).build();
    for a in [
        Action::PlayWarden,
        Action::PlaySurveyor,
        Action::PlayBounty(Resource::Clay, Resource::Clay),
        Action::PlayDecree(Resource::Salt),
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::IllegalMove(_)), "{a:?}: {err}");
    }
}

#[test]
fn only_one_charter_per_turn() {
    let mut game = base()
        .held(CharterKind::Bounty, P0, 1)
        .held(CharterKind::Warden, P0, 1)
        .build();
    ok(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Clay, Resource::Timber),
    );
    assert!(game.turn_state().unwrap().charter_played);
    let err = refused(&mut game, P0, &Action::PlayWarden);
    assert!(matches!(err, GameError::IllegalMove(_)), "{err}");
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::PlayWarden))
    );
    ok(&mut game, P0, &Action::EndTurn);
    assert!(!game.turn_state().unwrap().charter_played);
}

#[test]
fn charters_wait_for_roll_or_main() {
    for phase in [Phase::MoveStorm, Phase::FreeCauseways] {
        let mut s = base().held(CharterKind::Warden, P0, 1).phase(phase);
        if phase == Phase::FreeCauseways {
            s.free_causeways = 2;
        }
        let mut game = s.build();
        let err = refused(&mut game, P0, &Action::PlayWarden);
        assert!(
            matches!(err, GameError::WrongPhase { .. }),
            "{phase}: {err}"
        );
    }
}

// ---- warden ---------------------------------------------------------------------

#[test]
fn a_warden_in_the_main_phase_moves_the_storm_then_returns() {
    let mut game = base().held(CharterKind::Warden, P0, 2).build();
    let events = ok(&mut game, P0, &Action::PlayWarden);
    assert!(events.contains(&Event::CharterPlayed {
        player: P0,
        kind: CharterKind::Warden
    }));
    assert_eq!(game.turn_state().unwrap().phase, Phase::MoveStorm);
    assert_eq!(game.wardens_played().unwrap().get(&P0), Some(&1));
    assert_eq!(
        game.charters_held(P0).unwrap(),
        [] as [(isles::CardId, isles::CharterKind, u32); 0]
    );
    let storm = game.storm().unwrap();
    let to = if storm == TileId(0) {
        TileId(1)
    } else {
        TileId(0)
    };
    ok(
        &mut game,
        P0,
        &Action::MoveStorm {
            tile: to,
            victim: None,
        },
    );
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.rolled), (Phase::Main, true));
}

#[test]
fn a_warden_before_the_roll_returns_to_the_roll() {
    let mut game = base()
        .held(CharterKind::Warden, P0, 2)
        .held(CharterKind::Warden, P0, 2)
        .phase(Phase::Roll)
        .next_roll(5)
        .build();
    let listed = game.legal_actions(P0).unwrap();
    assert_eq!(listed, vec![Action::Roll, Action::PlayWarden]);
    ok(&mut game, P0, &Action::PlayWarden);
    assert_eq!(game.turn_state().unwrap().phase, Phase::MoveStorm);
    let storm = game.storm().unwrap();
    let to = if storm == TileId(0) {
        TileId(1)
    } else {
        TileId(0)
    };
    ok(
        &mut game,
        P0,
        &Action::MoveStorm {
            tile: to,
            victim: None,
        },
    );
    let s = game.turn_state().unwrap();
    assert_eq!(
        (s.phase, s.rolled, s.charter_played),
        (Phase::Roll, false, true)
    );
    // The second warden must wait for another turn.
    assert_eq!(game.legal_actions(P0).unwrap(), vec![Action::Roll]);
    refused(&mut game, P0, &Action::PlayWarden);
    ok(&mut game, P0, &Action::Roll);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
}

// ---- surveyor -------------------------------------------------------------------

#[test]
fn a_surveyor_builds_two_free_causeways() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = base().held(CharterKind::Surveyor, P0, 1).build();
    ok(&mut game, P0, &Action::PlaySurveyor);
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.free_causeways), (Phase::FreeCauseways, 2));
    // Only causeways now, and only connected ones.
    for a in [
        Action::EndTurn,
        Action::BuyCharter,
        Action::BuildOutpost(c[2]),
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
    let err = refused(&mut game, P0, &Action::BuildCauseway(geo.edge(c[3], c[4])));
    assert!(matches!(err, GameError::IllegalPlacement(_)), "{err}");
    assert!(
        game.legal_actions(P0)
            .unwrap()
            .iter()
            .all(|a| matches!(a, Action::BuildCauseway(_)))
    );
    ok(&mut game, P0, &Action::BuildCauseway(geo.edge(c[1], c[2])));
    assert_eq!(game.turn_state().unwrap().free_causeways, 1);
    assert_eq!(game.turn_state().unwrap().phase, Phase::FreeCauseways);
    ok(&mut game, P0, &Action::BuildCauseway(geo.edge(c[2], c[3])));
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.free_causeways), (Phase::Main, 0));
    assert_eq!(game.hand(P0).unwrap(), Bundle::EMPTY);
    assert_eq!(game.scores().unwrap()[0].causeways, 3);
}

#[test]
fn a_surveyor_before_the_roll_returns_to_the_roll() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = base()
        .held(CharterKind::Surveyor, P0, 1)
        .phase(Phase::Roll)
        .build();
    ok(&mut game, P0, &Action::PlaySurveyor);
    ok(&mut game, P0, &Action::BuildCauseway(geo.edge(c[1], c[2])));
    ok(&mut game, P0, &Action::BuildCauseway(geo.edge(c[2], c[3])));
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.rolled), (Phase::Roll, false));
}

/// Player 0 with an outpost and a tree of `n` causeways from it.
fn with_causeways(n: usize) -> Scenario {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut reached = vec![c[0]];
    let mut edges: Vec<EdgeId> = Vec::new();
    let mut i = 0;
    while edges.len() < n {
        let at = reached[i];
        for w in geo.neighbors(at) {
            if edges.len() < n && !reached.contains(&w) {
                reached.push(w);
                edges.push(geo.edge(at, w));
            }
        }
        i += 1;
    }
    let mut s = Scenario::new(SEED, 2).outpost(c[0], P0);
    for e in edges {
        s = s.causeway(e, P0);
    }
    s
}

#[test]
fn a_surveyor_with_one_piece_left_builds_one() {
    let mut game = with_causeways(14)
        .held(CharterKind::Surveyor, P0, 1)
        .build();
    ok(&mut game, P0, &Action::PlaySurveyor);
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.free_causeways), (Phase::FreeCauseways, 1));
    let a = game.legal_actions(P0).unwrap()[0].clone();
    ok(&mut game, P0, &a);
    let s = game.turn_state().unwrap();
    assert_eq!((s.phase, s.free_causeways), (Phase::Main, 0));
    assert_eq!(game.scores().unwrap()[0].causeways, 15);
}

#[test]
fn a_surveyor_with_no_pieces_left_does_nothing() {
    let mut game = with_causeways(15)
        .held(CharterKind::Surveyor, P0, 1)
        .build();
    let events = ok(&mut game, P0, &Action::PlaySurveyor);
    assert!(events.contains(&Event::CharterPlayed {
        player: P0,
        kind: CharterKind::Surveyor
    }));
    let s = game.turn_state().unwrap();
    assert_eq!(
        (s.phase, s.free_causeways, s.charter_played),
        (Phase::Main, 0, true)
    );
}

/// Player 0 has an outpost on the centre hex's top corner, hemmed in by
/// player 1 (outposts on corners 2 and 4): every side round corners 0 and 1
/// is player 1's except the one between them, which is open when `open`.
fn hemmed_in(open: bool) -> Scenario {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let ring: BTreeSet<VertexId> = c.iter().copied().collect();
    let outer = |v: VertexId| {
        geo.neighbors(v)
            .into_iter()
            .find(|w| !ring.contains(w))
            .unwrap()
    };
    let mut s = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .held(CharterKind::Surveyor, P0, 1)
        .outpost(c[2], P1)
        .outpost(c[4], P1)
        .path(&geo, P1, &[c[2], c[1], outer(c[1])])
        .path(&geo, P1, &[c[4], c[5], c[0], outer(c[0])]);
    if !open {
        s = s.causeway(geo.edge(c[0], c[1]), P1);
    }
    s
}

#[test]
fn a_surveyor_with_nowhere_to_build_does_nothing() {
    let mut game = hemmed_in(false).build();
    assert!(game.causeway_spots(P0).unwrap().is_empty());
    ok(&mut game, P0, &Action::PlaySurveyor);
    let st = game.turn_state().unwrap();
    assert_eq!(
        (st.phase, st.free_causeways, st.charter_played),
        (Phase::Main, 0, true)
    );
}

#[test]
fn a_surveyor_stops_when_the_network_is_hemmed_in() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = hemmed_in(true).build();
    let only = geo.edge(c[0], c[1]);
    assert_eq!(game.causeway_spots(P0).unwrap(), BTreeSet::from([only]));
    ok(&mut game, P0, &Action::PlaySurveyor);
    let st = game.turn_state().unwrap();
    assert_eq!((st.phase, st.free_causeways), (Phase::FreeCauseways, 2));
    ok(&mut game, P0, &Action::BuildCauseway(only));
    // Corner 1's other sides are player 1's: the second free causeway lapses.
    assert!(game.causeway_spots(P0).unwrap().is_empty());
    let st = game.turn_state().unwrap();
    assert_eq!((st.phase, st.free_causeways), (Phase::Main, 0));
    assert_eq!(game.legal_actions(P0).unwrap(), vec![Action::EndTurn]);
}

// ---- bounty ----------------------------------------------------------------------

#[test]
fn a_bounty_takes_two_resources_from_the_bank() {
    let mut game = base().held(CharterKind::Bounty, P0, 1).build();
    let events = ok(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Copper, Resource::Clay),
    );
    let got = b(&[(Resource::Copper, 1), (Resource::Clay, 1)]);
    assert!(events.contains(&Event::Transferred {
        to: Some(P0),
        from: None,
        bundle: got
    }));
    assert_eq!(game.hand(P0).unwrap(), got);
    assert_conserved(&game);
}

#[test]
fn a_bounty_may_take_two_of_one_resource() {
    let mut game = base().held(CharterKind::Bounty, P0, 1).build();
    ok(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Grain, Resource::Grain),
    );
    assert_eq!(game.hand(P0).unwrap(), Bundle::of(Resource::Grain, 2));
}

#[test]
fn a_bounty_is_limited_by_the_bank() {
    // Player 1 holds 18 grain: the bank has one.
    let mut game = base()
        .held(CharterKind::Bounty, P0, 1)
        .hand(P1, Bundle::of(Resource::Grain, 18))
        .build();
    let err = refused(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Grain, Resource::Grain),
    );
    assert!(matches!(err, GameError::BankShort(_)), "{err}");
    let listed = game.legal_actions(P0).unwrap();
    assert!(!listed.contains(&Action::PlayBounty(Resource::Grain, Resource::Grain)));
    assert!(listed.contains(&Action::PlayBounty(Resource::Salt, Resource::Grain)));
    // 15 distinct pairs, less the one the bank cannot pay.
    let bounties = listed
        .iter()
        .filter(|a| matches!(a, Action::PlayBounty(..)))
        .count();
    assert_eq!(bounties, 14);
    ok(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Grain, Resource::Salt),
    );
    assert_eq!(game.bank().unwrap()[Resource::Grain], 0);
}

// ---- decree ---------------------------------------------------------------------

#[test]
fn a_decree_collects_one_resource_from_everyone() {
    let mut game = base()
        .held(CharterKind::Decree, P0, 1)
        .hand(P0, b(&[(Resource::Salt, 1), (Resource::Clay, 1)]))
        .hand(P1, b(&[(Resource::Salt, 3), (Resource::Timber, 2)]))
        .hand(P2, b(&[(Resource::Copper, 2)]))
        .build();
    let events = ok(&mut game, P0, &Action::PlayDecree(Resource::Salt));
    assert_eq!(
        game.hand(P0).unwrap(),
        b(&[(Resource::Salt, 4), (Resource::Clay, 1)])
    );
    assert_eq!(game.hand(P1).unwrap(), Bundle::of(Resource::Timber, 2));
    assert_eq!(game.hand(P2).unwrap(), Bundle::of(Resource::Copper, 2));
    let transfers: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e, Event::Transferred { .. }))
        .collect();
    assert_eq!(
        transfers,
        vec![&Event::Transferred {
            to: Some(P0),
            from: Some(P1),
            bundle: Bundle::of(Resource::Salt, 3)
        }]
    );
    assert_conserved(&game);
}

#[test]
fn a_decree_nobody_can_answer_still_uses_the_charter() {
    let mut game = base().held(CharterKind::Decree, P0, 1).build();
    ok(&mut game, P0, &Action::PlayDecree(Resource::Copper));
    assert_eq!(
        game.charters_held(P0).unwrap(),
        [] as [(isles::CardId, isles::CharterKind, u32); 0]
    );
    assert!(game.turn_state().unwrap().charter_played);
    assert!(hands_empty(&game));
}

fn hands_empty(game: &isles::Game<relvar::InMemoryEngine>) -> bool {
    rules_support::hands(game).iter().all(Bundle::is_empty)
}

// ---- monument ---------------------------------------------------------------------

#[test]
fn monuments_are_never_played_and_count_only_in_total_points() {
    let game = base()
        .held(CharterKind::Monument, P0, 1)
        .held(CharterKind::Monument, P0, 5)
        .build();
    let listed = game.legal_actions(P0).unwrap();
    assert_eq!(listed, vec![Action::EndTurn]);
    let s = game.scores().unwrap()[0];
    assert_eq!((s.monuments, s.charters), (2, 2));
    assert_eq!(s.public_points(), 1);
    assert_eq!(s.total_points(), 3);
}

// ---- the deck ---------------------------------------------------------------------

/// `(card_id, position, kind)` for every card in a new game's deck.
fn deck(seed: u64) -> Vec<(i64, i64, String)> {
    use isles::rel::{get_int, get_text};
    use isles::schema::names as n;
    let game = rules_support::new_game(seed, 2);
    let db = game.database();
    let charters = db.query(n::CHARTER).unwrap();
    let mut out: Vec<(i64, i64, String)> = db
        .query(n::DECK)
        .unwrap()
        .tuples()
        .map(|t| {
            let id = get_int(t, "card_id").unwrap();
            let kind = charters
                .tuples()
                .find(|c| get_int(c, "card_id").unwrap() == id)
                .map(|c| get_text(c, "kind").unwrap().to_string())
                .unwrap();
            (id, get_int(t, "position").unwrap(), kind)
        })
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn card_ids_follow_the_deck_order() {
    for (id, position, _) in deck(SEED) {
        assert_eq!(id, position);
    }
}

#[test]
fn a_card_id_does_not_tell_its_kind() {
    // Across seeds the same id holds different kinds: knowing which ids
    // remain in the deck (or which an opponent drew) reveals no kind.
    for id in [0_usize, 13, 20, 24] {
        let kinds: BTreeSet<String> = (0..40).map(|seed| deck(seed)[id].2.clone()).collect();
        assert!(kinds.len() > 1, "card {id} is always a {kinds:?}");
    }
    // And the deck still holds every copy of every kind.
    let mut counts = std::collections::BTreeMap::<String, u32>::new();
    for (_, _, kind) in deck(SEED) {
        *counts.entry(kind).or_default() += 1;
    }
    for kind in CharterKind::ALL {
        assert_eq!(counts[kind.name()], kind.copies(), "{}", kind.name());
    }
}
