//! A game saved by Relvar's persistent engine resumes exactly where it was.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::rng::Rng;
use isles::{Config, Game, Seat};
use relvar::PersistentEngine;

fn step<E: relvar::StorageEngine>(game: &mut Game<E>, rng: &mut Rng) {
    let p = game.awaiting().unwrap()[0];
    let actions = game.legal_actions(p).unwrap();
    let a = actions[rng.below(actions.len() as u64) as usize].clone();
    game.apply(p, &a).unwrap();
}

#[test]
fn resumed_game_matches_an_uninterrupted_one() {
    let config = Config {
        seed: 21,
        seats: vec![Seat::human("a"), Seat::bot("b"), Seat::bot("c")],
    };
    let dir = tempfile::tempdir().unwrap();

    let mut reference = Game::new_in_memory(&config).unwrap();
    let mut r1 = Rng::new(5);
    for _ in 0..60 {
        step(&mut reference, &mut r1);
    }

    let mut r2 = Rng::new(5);
    {
        let mut saved = Game::create(PersistentEngine::open(dir.path()).unwrap(), &config).unwrap();
        for _ in 0..30 {
            step(&mut saved, &mut r2);
        }
    }
    let mut resumed = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    for _ in 0..30 {
        step(&mut resumed, &mut r2);
    }

    assert_eq!(
        resumed.turn_state().unwrap(),
        reference.turn_state().unwrap()
    );
    assert_eq!(resumed.scores().unwrap(), reference.scores().unwrap());
    assert_eq!(resumed.log(1000).unwrap(), reference.log(1000).unwrap());
}

#[test]
fn resume_refuses_an_empty_store() {
    let dir = tempfile::tempdir().unwrap();
    assert!(Game::resume(PersistentEngine::open(dir.path()).unwrap()).is_err());
}
