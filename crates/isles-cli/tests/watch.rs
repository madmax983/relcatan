//! `tuple-isles watch`: bots play a whole game.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Cursor;

use isles_cli::app;
use isles_cli::args::{self, Invocation};
use isles_cli::session::Outcome;

fn watch(line: &str) -> (Option<Outcome>, String) {
    let argv: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let inv = args::parse(&argv).unwrap();
    assert!(matches!(inv, Invocation::Watch(_)));
    let mut out = Vec::new();
    let outcome = app::run(&inv, Cursor::new(""), &mut out, false, false).unwrap();
    (outcome, String::from_utf8(out).unwrap())
}

#[test]
fn a_seeded_watch_ends_with_a_winner_and_final_scores() {
    let (outcome, text) = watch("watch --seed 2 --players 4 --max-turns 1500");
    let Some(Outcome::Won(winner)) = outcome else {
        panic!("no winner: {}", &text[text.len().saturating_sub(3000)..]);
    };
    let names = ["Rook", "Wren", "Finch", "Heron"];
    let name = names[usize::try_from(winner.0).unwrap()];
    assert!(text.contains(&format!("*** {name} wins with")), "{name}");
    assert!(text.contains("Final scores (monuments revealed):"));
    assert!(text.contains("game over"));
    assert!(text.contains("turn 1: Rook to play"));
    assert!(!text.contains('\x1b'));
    // The same seed plays the same game.
    let (again, text2) = watch("watch --seed 2 --players 4 --max-turns 1500");
    assert_eq!(again, outcome);
    assert_eq!(text2, text);
}

#[test]
fn a_watch_stops_at_the_turn_limit() {
    let (outcome, text) = watch("watch --seed 5 --players 2 --max-turns 3");
    assert_eq!(outcome, Some(Outcome::TurnLimit));
    assert!(text.contains("No winner after 3 turns"));
    assert!(text.contains("Final scores"));
    assert!(text.contains("Rook") && text.contains("Wren"));
    assert!(!text.contains("Finch"));
}

#[test]
fn a_watch_shows_bots_trading_with_each_other() {
    let (_, text) = watch("watch --seed 7 --players 3 --max-turns 1500");
    let offer = text
        .lines()
        .find(|l| l.contains(" offers "))
        .unwrap_or_else(|| panic!("no offer in the watch: {text}"));
    assert!(offer.contains(" for "), "{offer}");
    // Every offer is answered, publicly.
    let offers = text.matches(" offers ").count();
    let answers = text.matches("'s offer").count();
    assert_eq!(offers, answers, "{text}");
    assert!(text.contains(" accepts "), "{text}");
}
