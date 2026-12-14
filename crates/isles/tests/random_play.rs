//! Random legal play: every move `legal_actions` lists must apply cleanly,
//! and the database's assertions must hold throughout.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::rng::Rng;
use isles::{Action, Config, Game, Phase, PlayerId, Seat};

fn play(seed: u64, seats: usize, max_moves: usize) -> (Game<relvar::InMemoryEngine>, usize) {
    let config = Config {
        seed,
        seats: (0..seats).map(|i| Seat::bot(format!("p{i}"))).collect(),
    };
    let mut game = Game::new_in_memory(&config).unwrap();
    let mut rng = Rng::new(seed.wrapping_mul(31));
    let mut moves = 0;
    while moves < max_moves {
        let awaiting = game.awaiting().unwrap();
        let Some(&p) = awaiting.first() else { break };
        let actions = game.legal_actions(p).unwrap();
        assert!(
            !actions.is_empty(),
            "seed {seed}: player {p} is stuck in {:?}",
            game.turn_state().unwrap().phase
        );
        // Prefer building over ending the turn, so games go somewhere.
        let choice = if actions.len() > 1 && rng.below(4) > 0 {
            let non_end: Vec<&Action> = actions.iter().filter(|a| **a != Action::EndTurn).collect();
            non_end[rng.below(non_end.len() as u64) as usize].clone()
        } else {
            actions[rng.below(actions.len() as u64) as usize].clone()
        };
        if let Err(e) = game.apply(p, &choice) {
            panic!("seed {seed}: legal move {choice:?} by {p} failed: {e}");
        }
        moves += 1;
    }
    (game, moves)
}

#[test]
fn random_games_never_reject_a_legal_move() {
    for seed in 0..6 {
        let (game, _) = play(seed, 2 + (seed as usize % 3), 400);
        let state = game.turn_state().unwrap();
        assert!(state.turn > 0 || state.phase != Phase::SetupOutpost);
        game.scores().unwrap();
    }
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
