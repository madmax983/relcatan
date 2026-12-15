//! Winning: ten points on your own turn ends the game.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use std::collections::BTreeSet;

use isles::{Action, Award, CharterKind, Event, GameError, Phase, PlayerId, VertexId};
use rules_support::{Geo, P0, P1, P2, Room, Scenario, breaker, ok, plenty, points, refused};

const SEED: u64 = 41;

/// Player 0: four citadels and an outpost (9 points) with a free outpost
/// spot at the end of a causeway.
fn nine_points() -> (VertexId, Scenario) {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut s = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..3]);
    let avoid: BTreeSet<VertexId> = c[0..4].iter().copied().collect();
    for v in geo.spread(4, &avoid) {
        s = s.citadel(v, P0);
    }
    (c[2], s)
}

fn won(events: &[Event]) -> Option<PlayerId> {
    events.iter().find_map(|e| match e {
        Event::Won(p) => Some(*p),
        _ => None,
    })
}

#[test]
fn reaching_ten_points_wins() {
    let (spot, s) = nine_points();
    let mut game = s.hand(P0, plenty(1)).build();
    assert_eq!(points(&game, P0), 9);
    let events = ok(&mut game, P0, &Action::BuildOutpost(spot));
    assert_eq!(won(&events), Some(P0));
    assert_eq!(game.winner().unwrap(), Some(P0));
    assert_eq!(game.turn_state().unwrap().phase, Phase::Over);
    assert_eq!(game.awaiting().unwrap(), [] as [isles::PlayerId; 0]);
    assert!(game.log(1).unwrap()[0].contains("wins"));
}

#[test]
fn nine_points_do_not_win() {
    let (_, s) = nine_points();
    let mut game = s.build();
    let events = ok(&mut game, P0, &Action::EndTurn);
    assert_eq!(won(&events), None);
    assert_eq!(game.winner().unwrap(), None);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Roll);
}

#[test]
fn a_finished_game_refuses_every_move() {
    let (spot, s) = nine_points();
    let mut game = s.hand(P0, plenty(2)).build();
    ok(&mut game, P0, &Action::BuildOutpost(spot));
    for p in [P0, P1] {
        assert_eq!(game.legal_actions(p).unwrap(), [] as [isles::Action; 0]);
        for a in [
            Action::EndTurn,
            Action::Roll,
            Action::BuyCharter,
            Action::Discard(isles::Bundle::EMPTY),
        ] {
            let err = refused(&mut game, p, &a);
            assert!(matches!(err, GameError::GameOver), "{a:?}: {err}");
        }
    }
}

#[test]
fn a_bought_monument_can_win() {
    let (_, s) = nine_points();
    let mut game = s.top(CharterKind::Monument).hand(P0, plenty(1)).build();
    let events = ok(&mut game, P0, &Action::BuyCharter);
    assert_eq!(won(&events), Some(P0));
    let score = game.scores().unwrap()[0];
    assert_eq!((score.public_points(), score.total_points()), (9, 10));
}

#[test]
fn an_award_can_win() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 5);
    let mut s = Scenario::new(SEED, 2)
        .outpost(path[0], P0)
        .path(&geo, P0, &path[..5])
        .hand(P0, plenty(1));
    for v in geo.spread(4, &room.used) {
        s = s.citadel(v, P0);
    }
    let mut game = s.build();
    assert_eq!(points(&game, P0), 9);
    let last = geo.edge(path[4], path[5]);
    let events = ok(&mut game, P0, &Action::BuildCauseway(last));
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P0);
    assert_eq!(won(&events), Some(P0));
}

#[test]
fn ten_points_on_another_players_turn_wait_for_their_turn() {
    // Player 0 breaks player 2's line; player 1 inherits the Grand Causeway
    // and reaches 11 points during player 0's turn.
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let holder = room.line(&geo, 6);
    let (i, x, y) = breaker(&geo, &holder, &room);
    room.used.extend([x, y]);
    room.buildings.insert(y);
    let heir = room.line(&geo, 5);
    let mut s = Scenario::new(SEED, 3)
        .outpost(holder[0], P2)
        .path(&geo, P2, &holder)
        .award(Award::GrandCauseway, P2)
        .outpost(heir[0], P1)
        .path(&geo, P1, &heir)
        .outpost(y, P0)
        .path(&geo, P0, &[y, x, holder[i]])
        .hand(P0, plenty(1));
    let occupied: BTreeSet<VertexId> = room.used.iter().copied().chain([holder[i]]).collect();
    for v in geo.spread(4, &occupied) {
        s = s.citadel(v, P1);
    }
    let mut game = s.build();
    assert_eq!(points(&game, P1), 9);
    let events = ok(&mut game, P0, &Action::BuildOutpost(holder[i]));
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P1);
    assert_eq!(points(&game, P1), 11);
    assert_eq!(
        won(&events),
        None,
        "player 1 may not win on player 0's turn"
    );
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
    assert_eq!(game.winner().unwrap(), None);
    // As soon as the turn passes to player 1, player 1 wins.
    let events = ok(&mut game, P0, &Action::EndTurn);
    assert_eq!(won(&events), Some(P1));
    assert_eq!(game.winner().unwrap(), Some(P1));
}

#[test]
fn winning_with_free_causeways_left_ends_the_game() {
    // A surveyor's first free causeway takes the Grand Causeway and the
    // tenth point: the second free causeway is forfeit, as the game is over.
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 5);
    let mut s = Scenario::new(SEED, 2)
        .outpost(path[0], P0)
        .path(&geo, P0, &path[..5])
        .phase(Phase::FreeCauseways);
    s.free_causeways = 2;
    s.charter_played = true;
    for v in geo.spread(4, &room.used) {
        s = s.citadel(v, P0);
    }
    let mut game = s.build();
    let last = geo.edge(path[4], path[5]);
    let events = ok(&mut game, P0, &Action::BuildCauseway(last));
    assert_eq!(won(&events), Some(P0));
    let state = game.turn_state().unwrap();
    assert_eq!(state.phase, Phase::Over);
    assert_eq!(state.free_causeways, 0);
}
