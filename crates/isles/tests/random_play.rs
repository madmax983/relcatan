//! Random legal play: every move `legal_actions` lists must apply cleanly,
//! and so must well-formed trade offers (which it never lists); the
//! database's assertions must hold throughout, and the table's knowledge of
//! every hand must contain the hand after every move.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::rng::Rng;
use isles::{Action, Config, Event, Game, Phase, PlayerId, Seat};

/// Offers made, accepted and declined.
type Offers = (usize, usize, usize);

fn play(seed: u64, seats: usize, max_moves: usize) -> (Game<relvar::InMemoryEngine>, usize) {
    let (game, moves, _) = play_counting(seed, seats, max_moves);
    (game, moves)
}

fn play_counting(
    seed: u64,
    seats: usize,
    max_moves: usize,
) -> (Game<relvar::InMemoryEngine>, usize, Offers) {
    let config = Config {
        seed,
        seats: (0..seats).map(|i| Seat::bot(format!("p{i}"))).collect(),
    };
    let mut game = Game::new_in_memory(&config).unwrap();
    let mut rng = Rng::new(seed.wrapping_mul(31));
    let mut moves = 0;
    let mut offers = (0, 0, 0);
    while moves < max_moves {
        let awaiting = game.awaiting().unwrap();
        let Some(&p) = awaiting.first() else { break };
        let actions = game.legal_actions(p).unwrap();
        assert!(
            !actions.is_empty(),
            "seed {seed}: player {p} is stuck in {:?}",
            game.turn_state().unwrap().phase
        );
        // Now and then offer a trade; prefer building over ending the turn,
        // so games go somewhere.
        let offer = if rng.below(6) == 0 {
            rules_support::some_offer(&game, p, rng.next_u64())
        } else {
            None
        };
        let choice = offer.unwrap_or_else(|| {
            if actions.len() > 1 && rng.below(4) > 0 {
                let non_end: Vec<&Action> =
                    actions.iter().filter(|a| **a != Action::EndTurn).collect();
                non_end[rng.below(non_end.len() as u64) as usize].clone()
            } else {
                actions[rng.below(actions.len() as u64) as usize].clone()
            }
        });
        let events = game
            .apply(p, &choice)
            .unwrap_or_else(|e| panic!("seed {seed}: legal move {choice:?} by {p} failed: {e}"));
        rules_support::assert_knowledge_sound(&game);
        for e in events {
            match e {
                Event::Offered { .. } => offers.0 += 1,
                Event::OfferAccepted { .. } => offers.1 += 1,
                Event::OfferDeclined { .. } => offers.2 += 1,
                _ => {}
            }
        }
        moves += 1;
    }
    (game, moves, offers)
}

#[test]
fn random_games_never_reject_a_legal_move() {
    let mut total = (0, 0, 0);
    for seed in 0..6 {
        let (game, _, offers) = play_counting(seed, 2 + (seed as usize % 3), 400);
        let state = game.turn_state().unwrap();
        assert!(state.turn > 0 || state.phase != Phase::SetupOutpost);
        game.scores().unwrap();
        total = (total.0 + offers.0, total.1 + offers.1, total.2 + offers.2);
    }
    // Offers were made, and both answers given.
    let (made, accepted, declined) = total;
    assert!(accepted > 0 && declined > 0, "{total:?}");
    assert!(made >= accepted + declined, "{total:?}");
}

#[test]
fn moves_out_of_turn_are_refused() {
    let (mut game, _) = play(1, 3, 0);
    let err = game.apply(PlayerId(1), &Action::Roll).unwrap_err();
    assert!(err.is_rule_violation());
}

#[test]
#[ignore = "diagnostic"]
fn long_random_game_report() {
    let (game, moves) = play(3, 4, 4000);
    let state = game.turn_state().unwrap();
    println!(
        "moves {moves} turn {} phase {:?} winner {:?}",
        state.turn,
        state.phase,
        game.winner().unwrap()
    );
    for s in game.scores().unwrap() {
        println!("{s:?} pts {}", s.total_points());
    }
    println!("awards {:?}", game.awards().unwrap());
    println!("{}", game.log(15).unwrap().join("\n"));
}
