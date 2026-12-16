//! What the table knows about each hand (`KNOWN`, ADR 0007): every move
//! that changes a hand updates the table's knowledge in the same statement,
//! from what the move shows and nothing more, and the knowledge always
//! contains the real hand.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Bundle, CharterKind, Knowledge, Phase, PlayerId, Resource};
use rules_support::{G, Geo, P0, P1, P2, Scenario, b, new_game, ok, play_setup, refused};

const SEED: u64 = 29;

/// Every hand lies within what the table knows of it.
fn assert_sound(game: &G) {
    for (p, k) in game.knowledge().unwrap() {
        let hand = game.hand(p).unwrap();
        assert!(k.contains(&hand), "player {p}: {hand} outside {k:?}");
        assert!(k.low.covers(&Bundle::EMPTY) && k.high.covers(&k.low));
    }
}

fn known(game: &G, p: PlayerId) -> Knowledge {
    game.known(p).unwrap()
}

#[test]
fn a_new_game_knows_every_empty_hand() {
    let game = new_game(SEED, 4);
    let known = game.knowledge().unwrap();
    assert_eq!(known.len(), 4);
    assert!(
        known
            .values()
            .all(|k| *k == Knowledge::exact(Bundle::EMPTY))
    );
}

#[test]
fn starting_cards_are_seen_by_everyone() {
    let mut game = new_game(SEED, 3);
    play_setup(&mut game);
    for p in [P0, P1, P2] {
        assert_eq!(known(&game, p), Knowledge::exact(game.hand(p).unwrap()));
    }
}

#[test]
fn there_is_no_knowledge_of_a_player_who_is_not_seated() {
    let game = new_game(SEED, 2);
    assert!(game.known(PlayerId(2)).unwrap_err().is_rule_violation());
}

#[test]
fn production_is_seen_by_everyone() {
    let geo = Geo::new(SEED);
    let (t, v) = geo.lone_corner(&std::collections::BTreeSet::new());
    let token = geo.hex(t).token.unwrap();
    let r = geo.hex(t).terrain.resource().unwrap();
    let mut game = Scenario::new(SEED, 2)
        .phase(Phase::Roll)
        .next_roll(token)
        .outpost(v, P0)
        .build();
    ok(&mut game, P0, &Action::Roll);
    let hand = game.hand(P0).unwrap();
    assert!(hand[r] >= 1);
    assert_eq!(known(&game, P0), Knowledge::exact(hand));
    assert_sound(&game);
}

#[test]
fn a_bank_trade_can_make_a_hand_known() {
    // Four cards of unknown kinds, traded four timber for one clay: the
    // table saw the four go, so the one card left is the clay.
    let mut game = Scenario::new(SEED, 2)
        .hand(P0, Bundle::of(Resource::Timber, 4))
        .build();
    assert_eq!(known(&game, P0), Knowledge::vague(4));
    ok(
        &mut game,
        P0,
        &Action::BankTrade {
            give: Resource::Timber,
            get: Resource::Clay,
        },
    );
    assert_eq!(
        known(&game, P0),
        Knowledge::exact(Bundle::of(Resource::Clay, 1))
    );
}

#[test]
fn a_discard_is_seen_by_everyone() {
    let hand = b(&[(Resource::Timber, 4), (Resource::Clay, 4)]);
    let mut s = Scenario::new(SEED, 2)
        .phase(Phase::Discard)
        .hand(P1, hand)
        .known(P1, Knowledge::exact(hand));
    s.discard_due.push((P1, 4));
    let mut game = s.build();
    ok(
        &mut game,
        P1,
        &Action::Discard(b(&[(Resource::Timber, 3), (Resource::Clay, 1)])),
    );
    assert_eq!(
        known(&game, P1),
        Knowledge::exact(b(&[(Resource::Timber, 1), (Resource::Clay, 3)]))
    );
}

#[test]
fn a_charter_bought_is_paid_for_in_public() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let paid = b(&[
        (Resource::Salt, 1),
        (Resource::Grain, 1),
        (Resource::Copper, 1),
    ]);
    let mut game = Scenario::new(SEED, 2)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .hand(
            P0,
            paid.checked_add(&Bundle::of(Resource::Salt, 1)).unwrap(),
        )
        .top(CharterKind::Monument)
        .build();
    ok(&mut game, P0, &Action::BuyCharter);
    // One card left of four; the three paid were salt, grain and copper,
    // and the table knew nothing else.
    let k = known(&game, P0);
    assert_eq!(k.low, Bundle::EMPTY);
    assert_eq!(k.high, Bundle([1; 5]));
    assert_sound(&game);
}

#[test]
fn a_bounty_is_taken_in_public() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = Scenario::new(SEED, 3)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .held(CharterKind::Bounty, P0, 1)
        .build();
    ok(
        &mut game,
        P0,
        &Action::PlayBounty(Resource::Copper, Resource::Clay),
    );
    assert_eq!(
        known(&game, P0),
        Knowledge::exact(b(&[(Resource::Copper, 1), (Resource::Clay, 1)]))
    );
}

/// Regression: a decree takes *all* of a resource, so afterwards everyone
/// else surely holds none of it, even those who gave nothing (the table
/// only saw the transfers of those who gave some).
#[test]
fn a_decree_shows_that_nobody_else_holds_the_resource() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut game = Scenario::new(SEED, 3)
        .outpost(c[0], P0)
        .path(&geo, P0, &c[0..2])
        .held(CharterKind::Decree, P0, 1)
        .hand(P0, b(&[(Resource::Salt, 1), (Resource::Clay, 1)]))
        .hand(P1, b(&[(Resource::Salt, 3), (Resource::Timber, 2)]))
        .hand(P2, b(&[(Resource::Copper, 2)]))
        .build();
    ok(&mut game, P0, &Action::PlayDecree(Resource::Salt));
    for p in [P1, P2] {
        assert_eq!(known(&game, p).bounds(Resource::Salt), (0, 0), "{p}");
    }
    // The decree's player surely holds the three salt it was given.
    assert!(known(&game, P0).surely_covers(&Bundle::of(Resource::Salt, 3)));
    assert_sound(&game);
}

#[test]
fn an_offer_shows_the_proposer_holds_what_they_give() {
    let mut game = Scenario::new(SEED, 3)
        .hand(P0, Bundle::of(Resource::Timber, 2))
        .hand(P1, Bundle::of(Resource::Grain, 1))
        .build();
    assert!(!known(&game, P0).surely_covers(&Bundle::of(Resource::Timber, 1)));
    ok(
        &mut game,
        P0,
        &Action::OfferTrade {
            with: P1,
            give: Bundle::of(Resource::Timber, 1),
            get: Bundle::of(Resource::Grain, 1),
        },
    );
    assert!(known(&game, P0).surely_covers(&Bundle::of(Resource::Timber, 1)));
    // Declining shows nothing about the responder's hand.
    let before = known(&game, P1);
    ok(&mut game, P1, &Action::DeclineTrade);
    assert_eq!(known(&game, P1), before);
    assert_sound(&game);
}

#[test]
fn an_accepted_offer_moves_known_cards() {
    let mut game = Scenario::new(SEED, 2)
        .hand(P0, Bundle::of(Resource::Timber, 1))
        .known(P0, Knowledge::exact(Bundle::of(Resource::Timber, 1)))
        .hand(P1, Bundle::of(Resource::Grain, 1))
        .known(P1, Knowledge::exact(Bundle::of(Resource::Grain, 1)))
        .offer(
            P1,
            Bundle::of(Resource::Timber, 1),
            Bundle::of(Resource::Grain, 1),
        )
        .build();
    ok(&mut game, P1, &Action::AcceptTrade);
    assert_eq!(
        known(&game, P0),
        Knowledge::exact(Bundle::of(Resource::Grain, 1))
    );
    assert_eq!(
        known(&game, P1),
        Knowledge::exact(Bundle::of(Resource::Timber, 1))
    );
}

/// Everyone has an outpost on the centre hex; the storm is elsewhere and
/// must move.
fn raid_scene(victim_hand: Bundle, victim_known: Knowledge) -> (isles::TileId, G) {
    let geo = Geo::new(SEED);
    let centre = geo.centre();
    let c = centre.corners;
    let start = geo.dunes();
    assert_ne!(start, centre.id);
    let game = Scenario::new(SEED, 3)
        .phase(Phase::MoveStorm)
        .storm(start)
        .outpost(c[0], P0)
        .outpost(c[2], P1)
        .outpost(c[4], P2)
        .hand(P1, victim_hand)
        .known(P1, victim_known)
        .build();
    (centre.id, game)
}

#[test]
fn a_raid_is_seen_but_not_the_card_it_takes() {
    let hand = b(&[(Resource::Copper, 1), (Resource::Clay, 1)]);
    let (centre, mut game) = raid_scene(hand, Knowledge::exact(hand));
    ok(
        &mut game,
        P0,
        &Action::MoveStorm {
            tile: centre,
            victim: Some(P1),
        },
    );
    // The victim kept one of the two, the table cannot tell which.
    let victim = known(&game, P1);
    assert_eq!(victim.low, Bundle::EMPTY);
    assert_eq!(victim.high, hand);
    // The raider holds one card of some resource.
    let thief = known(&game, P0);
    assert_eq!(thief.low, Bundle::EMPTY);
    assert_eq!(thief.high, Bundle([1; 5]));
    assert_sound(&game);
}

#[test]
fn a_raid_on_a_hand_of_one_resource_still_shows_what_is_left() {
    let hand = Bundle::of(Resource::Copper, 2);
    let (centre, mut game) = raid_scene(hand, Knowledge::exact(hand));
    ok(
        &mut game,
        P0,
        &Action::MoveStorm {
            tile: centre,
            victim: Some(P1),
        },
    );
    assert_eq!(
        known(&game, P1),
        Knowledge::exact(Bundle::of(Resource::Copper, 1))
    );
    assert_sound(&game);
}

#[test]
fn a_refused_move_leaves_the_knowledge_unchanged() {
    // `refused` compares every relvar, KNOWN included.
    let mut game = Scenario::new(SEED, 2)
        .hand(P0, Bundle::of(Resource::Timber, 3))
        .build();
    refused(
        &mut game,
        P0,
        &Action::BankTrade {
            give: Resource::Timber,
            get: Resource::Clay,
        },
    );
    assert_eq!(known(&game, P0), Knowledge::vague(3));
}
