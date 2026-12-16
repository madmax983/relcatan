//! Trading: with the bank at 4:1, 3:1 and 2:1, and between players by
//! offers the other player accepts or declines.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::{Action, Bundle, Event, GameError, Phase, PlayerId, Resource};
use rules_support::{G, Geo, P0, P1, P2, Scenario, assert_conserved, b, ok, refused, snapshot};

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

// ---- between players: offers -------------------------------------------------

const fn offer(with: PlayerId, give: Bundle, get: Bundle) -> Action {
    Action::OfferTrade { with, give, get }
}

/// Player 0 (to play, main phase) holds 2 timber and 1 clay; player 1 holds
/// 3 grain; player 2 holds nothing.
fn traders() -> G {
    Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 2), (Resource::Clay, 1)]))
        .hand(P1, b(&[(Resource::Grain, 3)]))
        .build()
}

const fn t(n: u32) -> Bundle {
    Bundle::of(Resource::Timber, n)
}

const fn g(n: u32) -> Bundle {
    Bundle::of(Resource::Grain, n)
}

#[test]
fn an_offer_waits_for_the_other_players_answer() {
    let mut game = traders();
    let hands = (game.hand(P0).unwrap(), game.hand(P1).unwrap());
    let events = ok(&mut game, P0, &offer(P1, t(2), g(1)));
    assert_eq!(
        events,
        vec![Event::Offered {
            proposer: P0,
            responder: P1,
            give: t(2),
            get: g(1)
        }]
    );
    assert_eq!(game.turn_state().unwrap().phase, Phase::Offer);
    assert_eq!(game.awaiting().unwrap(), vec![P1]);
    assert_eq!(
        game.offer().unwrap(),
        Some(isles::Offer {
            proposer: P0,
            responder: P1,
            give: t(2),
            get: g(1)
        })
    );
    assert_eq!(game.offers_made().unwrap(), vec![P1]);
    // Nothing changes hands until the answer.
    assert_eq!((game.hand(P0).unwrap(), game.hand(P1).unwrap()), hands);
    assert!(game.log(1).unwrap()[0].contains("offers player 1 2 timber for 1 grain"));
}

#[test]
fn an_accepted_offer_swaps_the_cards() {
    let mut game = traders();
    ok(&mut game, P0, &offer(P1, t(2), g(1)));
    let events = ok(&mut game, P1, &Action::AcceptTrade);
    assert_eq!(
        events[0],
        Event::OfferAccepted {
            proposer: P0,
            responder: P1
        }
    );
    assert!(events.contains(&Event::Transferred {
        to: Some(P1),
        from: Some(P0),
        bundle: t(2)
    }));
    assert!(events.contains(&Event::Transferred {
        to: Some(P0),
        from: Some(P1),
        bundle: g(1)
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
    let state = game.turn_state().unwrap();
    assert_eq!(state.phase, Phase::Main);
    assert_eq!(state.current, P0);
    assert_eq!(game.offer().unwrap(), None);
    assert_eq!(game.awaiting().unwrap(), vec![P0]);
    // The offer still counts towards the turn's three.
    assert_eq!(game.offers_made().unwrap(), vec![P1]);
}

#[test]
fn a_declined_offer_changes_no_cards() {
    let mut game = traders();
    let hands = (game.hand(P0).unwrap(), game.hand(P1).unwrap());
    ok(&mut game, P0, &offer(P1, t(1), g(2)));
    let events = ok(&mut game, P1, &Action::DeclineTrade);
    assert_eq!(
        events,
        vec![Event::OfferDeclined {
            proposer: P0,
            responder: P1
        }]
    );
    assert_eq!((game.hand(P0).unwrap(), game.hand(P1).unwrap()), hands);
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
    assert_eq!(game.offer().unwrap(), None);
    assert!(game.log(1).unwrap()[0].contains("player 1 declines player 0's offer"));
    // The proposer plays on: another offer, then the end of the turn.
    ok(&mut game, P0, &offer(P1, t(1), g(1)));
    ok(&mut game, P1, &Action::AcceptTrade);
    ok(&mut game, P0, &Action::EndTurn);
}

#[test]
fn bad_offers_are_refused() {
    let mut game = traders();
    for (a, why) in [
        (offer(P0, t(1), g(1)), "with yourself"),
        (offer(PlayerId(3), t(1), g(1)), "with nobody"),
        (offer(P1, Bundle::EMPTY, g(1)), "giving nothing"),
        (offer(P1, t(1), Bundle::EMPTY), "getting nothing"),
        (
            offer(P1, b(&[(Resource::Timber, 1), (Resource::Grain, 1)]), g(1)),
            "grain both ways",
        ),
    ] {
        let err = refused(&mut game, P0, &a);
        assert!(matches!(err, GameError::IllegalMove(_)), "{why}: {err}");
    }
    let err = refused(&mut game, P0, &offer(P0, t(1), g(1)));
    assert!(err.to_string().contains("yourself"), "{err}");
    // The proposer must hold what they offer.
    let err = refused(&mut game, P0, &offer(P1, t(3), g(1)));
    assert!(
        matches!(err, GameError::CannotAfford { need, .. } if need == t(3)),
        "{err}"
    );
}

#[test]
fn an_offer_does_not_reveal_whether_the_responder_can_pay() {
    // Player 2 holds nothing, and player 1 too little: both offers are made.
    let mut game = traders();
    ok(&mut game, P0, &offer(P2, t(1), g(1)));
    assert_eq!(
        game.legal_actions(P2).unwrap(),
        vec![Action::DeclineTrade],
        "only the responder learns they cannot pay"
    );
    // Accepting what they cannot pay is refused, and changes nothing.
    let err = refused(&mut game, P2, &Action::AcceptTrade);
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    ok(&mut game, P2, &Action::DeclineTrade);
    ok(&mut game, P0, &offer(P1, t(1), g(4)));
    assert_eq!(game.legal_actions(P1).unwrap(), vec![Action::DeclineTrade]);
}

#[test]
fn the_responder_may_accept_when_they_can_pay() {
    let mut game = traders();
    ok(&mut game, P0, &offer(P1, t(1), g(3)));
    assert_eq!(
        game.legal_actions(P1).unwrap(),
        vec![Action::AcceptTrade, Action::DeclineTrade]
    );
    for p in [P0, P2] {
        assert_eq!(game.legal_actions(p).unwrap(), [] as [Action; 0]);
    }
}

#[test]
fn only_the_responder_answers_and_only_with_an_answer() {
    let mut game = traders();
    ok(&mut game, P0, &offer(P1, t(1), g(1)));
    // The proposer and the third player wait.
    for (p, a) in [
        (P0, Action::EndTurn),
        (P0, Action::AcceptTrade),
        (P0, offer(P1, t(1), g(1))),
        (P2, Action::DeclineTrade),
    ] {
        let err = refused(&mut game, p, &a);
        assert!(
            matches!(err, GameError::NotYourMove(q) if q == p),
            "{a:?}: {err}"
        );
    }
    // The responder may only answer.
    for a in [
        Action::EndTurn,
        Action::BuyCharter,
        offer(P0, g(1), t(1)),
        Action::BankTrade {
            give: Resource::Grain,
            get: Resource::Clay,
        },
    ] {
        let err = refused(&mut game, P1, &a);
        assert!(matches!(err, GameError::WrongPhase { .. }), "{a:?}: {err}");
    }
}

#[test]
fn answers_wait_for_an_offer() {
    let mut game = traders();
    for p in [P0, P1] {
        for a in [Action::AcceptTrade, Action::DeclineTrade] {
            let err = refused(&mut game, p, &a);
            assert!(
                matches!(
                    err,
                    GameError::WrongPhase { .. } | GameError::NotYourMove(_)
                ),
                "{a:?} by {p}: {err}"
            );
        }
    }
}

#[test]
fn offers_are_main_phase_moves_of_the_current_player() {
    let mut game = traders();
    let err = refused(&mut game, P1, &offer(P0, g(1), t(1)));
    assert!(matches!(err, GameError::NotYourMove(PlayerId(1))), "{err}");
    let mut game = Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 2)]))
        .hand(P1, b(&[(Resource::Grain, 3)]))
        .phase(Phase::Roll)
        .build();
    let err = refused(&mut game, P0, &offer(P1, t(1), g(1)));
    assert!(matches!(err, GameError::WrongPhase { .. }), "{err}");
}

#[test]
fn three_offers_a_turn_at_most() {
    let mut game = Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 5)]))
        .hand(P1, b(&[(Resource::Grain, 3)]))
        .build();
    // Even to the same player, with different terms.
    for k in 1..=3 {
        ok(&mut game, P0, &offer(P1, t(k), g(1)));
        ok(&mut game, P1, &Action::DeclineTrade);
    }
    assert_eq!(game.offers_made().unwrap(), vec![P1, P1, P1]);
    let err = refused(&mut game, P0, &offer(P2, t(1), g(1)));
    assert!(
        matches!(&err, GameError::IllegalMove(m) if m.contains("3 offers")),
        "{err}"
    );
    // The next turn starts with a fresh allowance.
    ok(&mut game, P0, &Action::EndTurn);
    assert_eq!(game.offers_made().unwrap(), [] as [PlayerId; 0]);
    let mut game = rules_support::set_state(game, |s| {
        s.phase = Phase::Main;
        s.rolled = true;
    });
    ok(&mut game, P1, &offer(P0, g(1), t(1)));
    assert_eq!(game.offers_made().unwrap(), vec![P0]);
}

#[test]
fn the_offers_declined_this_turn_are_recorded_until_it_ends() {
    let mut game = Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 5)]))
        .hand(P1, b(&[(Resource::Grain, 3)]))
        .hand(P2, b(&[(Resource::Grain, 3)]))
        .build();
    assert_eq!(game.offers_declined().unwrap(), vec![]);
    ok(&mut game, P0, &offer(P1, t(1), g(1)));
    // A pending offer is not declined yet.
    assert_eq!(game.offers_declined().unwrap(), vec![]);
    ok(&mut game, P1, &Action::DeclineTrade);
    ok(&mut game, P0, &offer(P2, t(1), g(1)));
    ok(&mut game, P2, &Action::AcceptTrade);
    ok(&mut game, P0, &offer(P1, t(2), g(1)));
    ok(&mut game, P1, &Action::DeclineTrade);
    // Only the declined ones, in the order they were made.
    let declined = |game: &G| -> Vec<(PlayerId, Bundle, Bundle)> {
        game.offers_declined()
            .unwrap()
            .into_iter()
            .map(|o| {
                assert_eq!(o.proposer, P0);
                (o.responder, o.give, o.get)
            })
            .collect()
    };
    assert_eq!(declined(&game), vec![(P1, t(1), g(1)), (P1, t(2), g(1))]);
    ok(&mut game, P0, &Action::EndTurn);
    assert_eq!(declined(&game), vec![]);
}

#[test]
fn offers_are_never_listed() {
    let game = traders();
    assert!(
        !game
            .legal_actions(P0)
            .unwrap()
            .iter()
            .any(|a| matches!(a, Action::OfferTrade { .. }))
    );
}

#[test]
fn a_refused_answer_leaves_the_offer_pending() {
    let mut game = Scenario::new(SEED, 2)
        .hand(P0, t(1))
        .offer(P1, t(1), g(1))
        .build();
    let before = snapshot(&game);
    let err = refused(&mut game, P1, &Action::AcceptTrade);
    assert!(matches!(err, GameError::CannotAfford { .. }), "{err}");
    assert_eq!(snapshot(&game), before);
    assert_eq!(game.awaiting().unwrap(), vec![P1]);
}
