//! A game saved by Relvar's persistent engine resumes exactly where it was.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::rng::Rng;
use isles::{Action, Config, Game, Phase, Seat, bot};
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

#[test]
fn a_save_with_an_offer_pending_resumes_into_the_offer() {
    let config = Config {
        seed: 9,
        seats: (0..3).map(|i| Seat::bot(format!("bot {i}"))).collect(),
    };
    let dir = tempfile::tempdir().unwrap();
    let (offer, made, log) = {
        let mut game = Game::create(PersistentEngine::open(dir.path()).unwrap(), &config).unwrap();
        // Bots play until one of them makes an offer its responder can pay.
        while game.turn_state().unwrap().phase != Phase::Offer
            || !game
                .legal_actions(game.awaiting().unwrap()[0])
                .unwrap()
                .contains(&Action::AcceptTrade)
        {
            assert!(game.winner().unwrap().is_none(), "no bot made an offer");
            let p = game.awaiting().unwrap()[0];
            let a = bot::choose(&game, p).unwrap();
            game.apply(p, &a).unwrap();
        }
        (
            game.offer().unwrap().unwrap(),
            game.offers_made().unwrap(),
            game.log(1000).unwrap(),
        )
    };
    let mut game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    assert_eq!(game.turn_state().unwrap().phase, Phase::Offer);
    assert_eq!(game.offer().unwrap(), Some(offer));
    assert_eq!(game.offers_made().unwrap(), made);
    assert_eq!(game.awaiting().unwrap(), vec![offer.responder]);
    assert_eq!(game.log(1000).unwrap(), log);
    // The responder answers in the resumed game.
    let before = game.hand(offer.proposer).unwrap();
    game.apply(offer.responder, &Action::AcceptTrade).unwrap();
    let after = game.hand(offer.proposer).unwrap();
    assert_eq!(
        after.checked_add(&offer.give),
        before.checked_add(&offer.get)
    );
    assert_eq!(game.turn_state().unwrap().phase, Phase::Main);
    assert_eq!(game.offer().unwrap(), None);
}
