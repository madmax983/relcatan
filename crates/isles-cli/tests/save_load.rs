//! `--save DIR` keeps every move in Relvar's persistent engine; `load DIR`
//! carries on from there.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Cursor;
use std::path::Path;

use isles::{Game, Phase, PlayerId};
use isles_cli::app;
use isles_cli::args::{self, Invocation};
use isles_cli::session::Outcome;

fn run(argv: &[&str], script: &str) -> anyhow::Result<(Option<Outcome>, String)> {
    let argv: Vec<String> = argv.iter().map(|s| (*s).to_string()).collect();
    let inv = args::parse(&argv).unwrap();
    let mut out = Vec::new();
    let outcome = app::run(&inv, Cursor::new(script.to_string()), &mut out, false, true)?;
    Ok((outcome, String::from_utf8(out).unwrap()))
}

fn snapshot(dir: &Path) -> (isles::TurnState, Vec<String>) {
    let game = app::load_saved(dir).unwrap();
    (game.turn_state().unwrap(), game.log(10_000).unwrap())
}

#[test]
fn save_then_load_and_continue() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("game");
    let d = dir.to_str().unwrap();
    let seats = "Ada:human,Rook:bot,Wren:bot";

    // Setup by move numbers, then quit.
    let (outcome, text) = run(
        &["new", "--seed", "11", "--players", seats, "--save", d],
        "1\n1\n1\n1\nq\n",
    )
    .unwrap();
    assert_eq!(outcome, Some(Outcome::Quit));
    assert!(text.contains(&format!("Every move is saved in {d}")));
    assert!(text.contains(&format!("Resume with: tuple-isles load {d}")));
    let (saved, log) = snapshot(&dir);
    assert_eq!((saved.phase, saved.current), (Phase::Roll, PlayerId(0)));

    // A second new game may not overwrite it.
    let err = run(&["new", "--save", d], "q\n").unwrap_err();
    assert!(err.to_string().contains("already holds a game"), "{err}");

    // Load, look around, roll and quit: the state is where we left it.
    let (outcome, text) = run(&["load", d], "s\nr\nq\n").unwrap();
    assert_eq!(outcome, Some(Outcome::Quit));
    assert!(text.contains("Resumed the game saved in"), "{text}");
    assert!(text.contains("turn 1, phase: roll"));
    assert!(text.contains("Ada rolled"));
    let (after, log_after) = snapshot(&dir);
    assert_ne!(after.phase, Phase::Roll);
    assert_eq!(log_after[..log.len()], log[..], "history is kept");
    assert!(log_after.len() > log.len());

    // The saved game continues exactly as an uninterrupted one would.
    let reference = {
        let inv = args::parse(&[
            "new".into(),
            "--seed".into(),
            "11".into(),
            "--players".into(),
            seats.into(),
        ])
        .unwrap();
        let Invocation::New(new) = inv else { panic!() };
        let mut game = Game::new_in_memory(&new.config(0)).unwrap();
        let mut session = isles_cli::session::Session::new(
            game,
            Cursor::new("1\n1\n1\n1\nr\nq\n"),
            Vec::new(),
            isles_cli::session::Options::default(),
        )
        .unwrap();
        session.run().unwrap();
        game = session.into_parts().0;
        (game.turn_state().unwrap(), game.log(10_000).unwrap())
    };
    assert_eq!(reference.0, after);
    assert_eq!(reference.1, log_after);
}

#[test]
fn loading_needs_a_saved_game() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("nowhere");
    let err = run(&["load", missing.to_str().unwrap()], "").unwrap_err();
    assert!(err.to_string().contains("no saved game"), "{err}");
    let empty = tmp.path().join("empty");
    std::fs::create_dir(&empty).unwrap();
    std::fs::write(empty.join("notes.txt"), "mine").unwrap();
    let err = run(&["load", empty.to_str().unwrap()], "").unwrap_err();
    assert!(format!("{err:#}").contains("no saved game in"), "{err:#}");
    // Nothing was created there: the directory is as it was.
    let entries: Vec<_> = std::fs::read_dir(&empty)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(entries, vec![std::ffi::OsString::from("notes.txt")]);
}

#[test]
fn a_new_saved_game_refuses_an_existing_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("taken");
    std::fs::create_dir(&dir).unwrap();
    let err = run(&["new", "--save", dir.to_str().unwrap()], "q\n").unwrap_err();
    let msg = format!("{err:#}");
    assert!(msg.contains("is not a saved Tuple Isles game"), "{msg}");
    assert!(msg.contains("delete it"), "{msg}");
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "left untouched"
    );
}

#[test]
fn a_failed_start_leaves_no_directory_behind() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("game");
    // One seat is not a game: creation fails part-way.
    let config = isles::Config {
        seed: 1,
        seats: vec![isles::Seat::human("Ada")],
    };
    assert!(app::create_saved(&dir, &config).is_err());
    assert!(!dir.exists());
    assert_eq!(
        std::fs::read_dir(tmp.path()).unwrap().count(),
        0,
        "no staging directory is left either"
    );
    // A good start creates the directory, holding a game.
    let config = isles::Config {
        seed: 1,
        seats: vec![isles::Seat::human("Ada"), isles::Seat::bot("Rook")],
    };
    let game = app::create_saved(&dir, &config).unwrap();
    drop(game);
    assert!(app::load_saved(&dir).is_ok());
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
}
