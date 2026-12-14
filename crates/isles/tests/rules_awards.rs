//! The Grand Causeway and the Wardens' Banner.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Award, CharterKind, Event, PlayerId, TileId, VertexId};
use rules_support::{Geo, P0, P1, P2, Room, Scenario, breaker, ok, plenty, points};

const SEED: u64 = 37;

fn award_events(events: &[Event]) -> Vec<(Award, Option<PlayerId>)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::AwardChanged { award, holder } => Some((*award, *holder)),
            _ => None,
        })
        .collect()
}

fn line_scenario(geo: &Geo, s: Scenario, p: PlayerId, path: &[VertexId], built: usize) -> Scenario {
    s.outpost(path[0], p).path(geo, p, &path[..=built])
}

// ---- the Grand Causeway ---------------------------------------------------------

#[test]
fn five_unbroken_causeways_earn_the_grand_causeway() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 6);
    let mut game = line_scenario(&geo, Scenario::new(SEED, 2), P0, &path, 3)
        .hand(P0, plenty(3))
        .build();
    let edges = geo.path_edges(&path);
    let events = ok(&mut game, P0, &Action::BuildCauseway(edges[3]));
    assert_eq!(
        award_events(&events),
        [] as [(isles::Award, std::option::Option<isles::PlayerId>); 0]
    );
    assert_eq!(game.longest_causeways().unwrap()[&P0], 4);
    assert!(game.awards().unwrap().is_empty());
    let events = ok(&mut game, P0, &Action::BuildCauseway(edges[4]));
    assert_eq!(
        award_events(&events),
        vec![(Award::GrandCauseway, Some(P0))]
    );
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P0);
    let s = game.scores().unwrap()[0];
    assert_eq!((s.awards, s.longest_causeway, s.total_points()), (1, 5, 3));
    // A sixth keeps it without another event.
    let events = ok(&mut game, P0, &Action::BuildCauseway(edges[5]));
    assert_eq!(
        award_events(&events),
        [] as [(isles::Award, std::option::Option<isles::PlayerId>); 0]
    );
}

#[test]
fn equalling_the_holder_is_not_enough() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let p0 = room.line(&geo, 5);
    let p1 = room.line(&geo, 6);
    let mut game = line_scenario(&geo, Scenario::new(SEED, 2), P0, &p0, 5);
    game = line_scenario(&geo, game, P1, &p1, 4)
        .award(Award::GrandCauseway, P0)
        .current(P1)
        .hand(P1, plenty(3));
    let mut game = game.build();
    let edges = geo.path_edges(&p1);
    let events = ok(&mut game, P1, &Action::BuildCauseway(edges[4]));
    assert!(award_events(&events).is_empty(), "{events:?}");
    assert_eq!(game.longest_causeways().unwrap()[&P1], 5);
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P0);
    // Strictly longer takes it.
    let events = ok(&mut game, P1, &Action::BuildCauseway(edges[5]));
    assert_eq!(
        award_events(&events),
        vec![(Award::GrandCauseway, Some(P1))]
    );
    assert_eq!(points(&game, P0), 1);
    assert_eq!(points(&game, P1), 3);
}

#[test]
fn an_opponent_outpost_breaks_the_grand_causeway() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 6);
    let (i, x, y) = breaker(&geo, &path, &room);
    let mut game = line_scenario(&geo, Scenario::new(SEED, 2), P0, &path, 6)
        .award(Award::GrandCauseway, P0)
        .outpost(y, P1)
        .path(&geo, P1, &[y, x, path[i]])
        .current(P1)
        .hand(P1, plenty(1))
        .build();
    assert_eq!(points(&game, P0), 3);
    let events = ok(&mut game, P1, &Action::BuildOutpost(path[i]));
    assert_eq!(
        game.longest_causeways().unwrap()[&P0],
        (i.max(6 - i)) as u32
    );
    assert_eq!(award_events(&events), vec![(Award::GrandCauseway, None)]);
    assert!(game.awards().unwrap().is_empty());
    assert_eq!(points(&game, P0), 1);
    // Player 0 cannot build on through the new outpost.
    let spots = game.causeway_spots(P0).unwrap();
    for e in geo.edges_at(path[i]) {
        assert!(!spots.contains(&e));
    }
}

#[test]
fn nobody_holds_it_when_the_holder_drops_and_others_tie() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 6);
    let (i, x, y) = breaker(&geo, &path, &room);
    room.used.extend([x, y]);
    room.buildings.insert(y);
    let l1 = room.line(&geo, 5);
    let l2 = room.line(&geo, 5);
    let mut s = line_scenario(&geo, Scenario::new(SEED, 3), P0, &path, 6);
    s = line_scenario(&geo, s, P1, &l1, 5);
    s = line_scenario(&geo, s, P2, &l2, 5);
    let mut game = s
        .award(Award::GrandCauseway, P0)
        .outpost(y, P1)
        .path(&geo, P1, &[y, x, path[i]])
        .current(P1)
        .hand(P1, plenty(1))
        .build();
    let longest = game.longest_causeways().unwrap();
    assert_eq!((longest[&P0], longest[&P1], longest[&P2]), (6, 5, 5));
    let events = ok(&mut game, P1, &Action::BuildOutpost(path[i]));
    assert_eq!(award_events(&events), vec![(Award::GrandCauseway, None)]);
    assert!(game.awards().unwrap().is_empty());
}

#[test]
fn the_holder_dropping_to_a_lone_leader_passes_the_award() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 6);
    let (i, x, y) = breaker(&geo, &path, &room);
    room.used.extend([x, y]);
    room.buildings.insert(y);
    let l2 = room.line(&geo, 5);
    let mut s = line_scenario(&geo, Scenario::new(SEED, 3), P0, &path, 6);
    s = line_scenario(&geo, s, P2, &l2, 5);
    let mut game = s
        .award(Award::GrandCauseway, P0)
        .outpost(y, P1)
        .path(&geo, P1, &[y, x, path[i]])
        .current(P1)
        .hand(P1, plenty(1))
        .build();
    let events = ok(&mut game, P1, &Action::BuildOutpost(path[i]));
    assert_eq!(
        award_events(&events),
        vec![(Award::GrandCauseway, Some(P2))]
    );
    assert_eq!(points(&game, P2), 3);
}

#[test]
fn a_broken_holder_still_tied_for_longest_keeps_it() {
    // The holder's line of 7 is broken to 5, equal to player 2's 5: a tie
    // keeps the award with its holder (rules.md, "a tie keeps it").
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 7);
    // Break it at index 2: the longer remaining part has 5 sides.
    let v = path[2];
    let (x, y) = geo
        .neighbors(v)
        .into_iter()
        .filter(|x| !path.contains(x))
        .find_map(|x| {
            geo.neighbors(x)
                .into_iter()
                .find(|&y| {
                    y != v && !room.used.contains(&y) && !geo.closed(&room.buildings).contains(&y)
                })
                .map(|y| (x, y))
        })
        .unwrap();
    room.used.extend([x, y]);
    room.buildings.insert(y);
    let l2 = room.line(&geo, 5);
    let mut s = line_scenario(&geo, Scenario::new(SEED, 3), P0, &path, 7);
    s = line_scenario(&geo, s, P2, &l2, 5);
    let mut game = s
        .award(Award::GrandCauseway, P0)
        .outpost(y, P1)
        .path(&geo, P1, &[y, x, v])
        .current(P1)
        .hand(P1, plenty(1))
        .build();
    let events = ok(&mut game, P1, &Action::BuildOutpost(v));
    assert_eq!(game.longest_causeways().unwrap()[&P0], 5);
    assert!(award_events(&events).is_empty(), "{events:?}");
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P0);
}

#[test]
fn opponents_at_both_ends_do_not_break_a_causeway() {
    // P1 holds outposts at both ends of P0's line, with nothing in between:
    // a causeway is broken only where an opponent stands inside it, so all
    // five segments count and earn the Grand Causeway.
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 5);
    let mut game = Scenario::new(SEED, 2)
        .outpost(path[2], P0)
        .outpost(path[0], P1)
        .outpost(path[5], P1)
        .path(&geo, P0, &path[..=4])
        .hand(P0, plenty(3))
        .build();
    let edges = geo.path_edges(&path);
    assert_eq!(game.longest_causeways().unwrap()[&P0], 4);
    let events = ok(&mut game, P0, &Action::BuildCauseway(edges[4]));
    assert_eq!(game.longest_causeways().unwrap()[&P0], 5);
    assert_eq!(
        award_events(&events),
        vec![(Award::GrandCauseway, Some(P0))]
    );
    assert_eq!(game.awards().unwrap()[&Award::GrandCauseway], P0);
}

#[test]
fn own_outposts_do_not_break_a_causeway() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 6);
    let game = line_scenario(&geo, Scenario::new(SEED, 2), P0, &path, 6)
        .outpost(path[3], P0)
        .build();
    assert_eq!(game.longest_causeways().unwrap()[&P0], 6);
}

#[test]
fn the_award_is_settled_after_the_next_move() {
    // A position written with a qualifying line but no holder is fixed up
    // by the next successful move.
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 5);
    let mut game = line_scenario(&geo, Scenario::new(SEED, 2), P0, &path, 5).build();
    assert!(game.awards().unwrap().is_empty());
    let events = ok(&mut game, P0, &Action::EndTurn);
    assert_eq!(
        award_events(&events),
        vec![(Award::GrandCauseway, Some(P0))]
    );
}

// ---- the Wardens' Banner --------------------------------------------------------

fn wardens(played: &[(PlayerId, usize)], holder: Option<PlayerId>) -> Scenario {
    let mut s = Scenario::new(SEED, 3).held(CharterKind::Warden, P0, 1);
    for &(p, n) in played {
        for _ in 0..n {
            s = s.played(CharterKind::Warden, p);
        }
    }
    if let Some(h) = holder {
        s = s.award(Award::WardensBanner, h);
    }
    s
}

fn move_storm_away(game: &mut isles::Game<relvar::InMemoryEngine>) {
    let storm = game.storm().unwrap();
    let to = if storm == TileId(0) {
        TileId(1)
    } else {
        TileId(0)
    };
    ok(
        game,
        P0,
        &Action::MoveStorm {
            tile: to,
            victim: None,
        },
    );
}

#[test]
fn the_third_warden_earns_the_banner() {
    let mut game = wardens(&[(P0, 2)], None).build();
    let events = ok(&mut game, P0, &Action::PlayWarden);
    assert_eq!(
        award_events(&events),
        vec![(Award::WardensBanner, Some(P0))]
    );
    assert_eq!(game.wardens_played().unwrap()[&P0], 3);
    assert_eq!(points(&game, P0), 2);
    move_storm_away(&mut game);
    assert_eq!(game.awards().unwrap()[&Award::WardensBanner], P0);
}

#[test]
fn two_wardens_are_not_enough() {
    let mut game = wardens(&[(P0, 1)], None).build();
    let events = ok(&mut game, P0, &Action::PlayWarden);
    assert_eq!(
        award_events(&events),
        [] as [(isles::Award, std::option::Option<isles::PlayerId>); 0]
    );
    assert!(game.awards().unwrap().is_empty());
}

#[test]
fn equalling_the_banner_holder_is_not_enough() {
    let mut game = wardens(&[(P0, 2), (P1, 3)], Some(P1)).build();
    let events = ok(&mut game, P0, &Action::PlayWarden);
    assert_eq!(
        award_events(&events),
        [] as [(isles::Award, std::option::Option<isles::PlayerId>); 0]
    );
    assert_eq!(game.awards().unwrap()[&Award::WardensBanner], P1);
}

#[test]
fn more_wardens_than_the_holder_take_the_banner() {
    let mut game = wardens(&[(P0, 3), (P1, 3)], Some(P1)).build();
    let events = ok(&mut game, P0, &Action::PlayWarden);
    assert_eq!(
        award_events(&events),
        vec![(Award::WardensBanner, Some(P0))]
    );
    assert_eq!(points(&game, P1), 0);
}

#[test]
fn both_awards_count_two_points_each() {
    let geo = Geo::new(SEED);
    let mut room = Room::default();
    let path = room.line(&geo, 5);
    let game = line_scenario(&geo, wardens(&[(P0, 3)], None), P0, &path, 5)
        .award(Award::WardensBanner, P0)
        .award(Award::GrandCauseway, P0)
        .build();
    let s = game.scores().unwrap()[0];
    assert_eq!((s.awards, s.public_points(), s.total_points()), (2, 5, 5));
}
