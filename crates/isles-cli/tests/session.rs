//! Scripted sessions: a human seat (or two) typing commands, bots playing
//! the other seats.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Cursor;

use isles::{Action, BuildingKind, Bundle, Config, Game, Phase, PlayerId, Resource, Seat, bot};
use isles_cli::render::strip_ansi;
use isles_cli::session::{Options, Outcome, Session};
use relvar::InMemoryEngine;

type Memory = Game<InMemoryEngine>;

fn new_game(seed: u64, seats: Vec<Seat>) -> Memory {
    Game::new_in_memory(&Config { seed, seats }).unwrap()
}

fn ada_and_bots(seed: u64) -> Memory {
    new_game(
        seed,
        vec![Seat::human("Ada"), Seat::bot("Rook"), Seat::bot("Wren")],
    )
}

/// Runs `script` against `game` (echoing input, plain text); returns the
/// outcome, the game and the transcript.
fn run(game: Memory, script: &str) -> (Outcome, Memory, String) {
    let mut session = Session::new(
        game,
        Cursor::new(script.to_string()),
        Vec::new(),
        Options {
            echo: true,
            ..Options::default()
        },
    )
    .unwrap();
    session.intro().unwrap();
    let outcome = session.run().unwrap();
    let (game, out) = session.into_parts();
    (outcome, game, String::from_utf8(out).unwrap())
}

/// Plays first-listed moves for everyone until `stop` holds.
fn advance(game: &mut Memory, stop: impl Fn(&Memory) -> bool) -> bool {
    for _ in 0..5000 {
        if stop(game) {
            return true;
        }
        let Some(&p) = game.awaiting().unwrap().first() else {
            return false;
        };
        let a = bot::choose(game, p).unwrap();
        game.apply(p, &a).unwrap();
    }
    false
}

fn phase(game: &Memory) -> Phase {
    game.turn_state().unwrap().phase
}

const ADA: PlayerId = PlayerId(0);

#[test]
fn setup_by_move_numbers_then_quit() {
    let (outcome, game, text) = run(ada_and_bots(5), "1\n1\n1\n1\nquit\n");
    assert_eq!(outcome, Outcome::Quit);
    let state = game.turn_state().unwrap();
    assert_eq!(state.phase, Phase::Roll, "{text}");
    assert_eq!(state.current, ADA);
    assert_eq!(
        game.buildings_of(ADA, BuildingKind::Outpost).unwrap().len(),
        2
    );
    assert!(text.contains("Ada built an outpost"), "{text}");
    assert!(text.contains("Rook built an outpost"));
    assert!(text.contains("turn 1: Ada to play"));
    assert!(text.contains("Goodbye"));
    assert!(!text.contains('\x1b'), "plain output has no escape codes");
}

#[test]
fn setup_by_explicit_commands() {
    // Work out a legal causeway for an outpost at corner 20 on a copy.
    let mut probe = ada_and_bots(8);
    probe
        .apply(ADA, &Action::BuildOutpost(isles::VertexId(20)))
        .unwrap();
    let Action::BuildCauseway(side) = probe.legal_actions(ADA).unwrap()[0] else {
        panic!("expected a causeway")
    };
    let script = format!("build outpost 20\nroad {side}\nmoves\nboard\nq\n");
    let (outcome, game, text) = run(ada_and_bots(8), &script);
    assert_eq!(outcome, Outcome::Quit);
    assert!(
        game.buildings_of(ADA, BuildingKind::Outpost)
            .unwrap()
            .contains(&isles::VertexId(20))
    );
    assert!(
        text.contains(&format!("Ada built a causeway on side {side}")),
        "{text}"
    );
    // The bots took their turns and Ada is placing her second outpost.
    assert_eq!(phase(&game), Phase::SetupOutpost);
    assert!(text.contains("build an outpost at corner"));
}

#[test]
fn bad_input_is_explained_and_the_prompt_returns() {
    let script = "fly\nbuild outpost 999\nroll\nbuild outpost\n0\n99\noffer Rook 1 clay for 1 salt\nplay monument\nq\n";
    let (outcome, game, text) = run(ada_and_bots(1), script);
    assert_eq!(outcome, Outcome::Quit);
    assert_eq!(phase(&game), Phase::SetupOutpost, "nothing changed");
    assert!(text.contains("unknown command \"fly\""), "{text}");
    assert!(text.contains("illegal placement"));
    assert!(text.contains("not allowed now"));
    assert!(text.contains("which corner"));
    assert!(text.contains("numbered from 1"));
    assert!(text.contains("there are only 54 moves"));
    assert!(text.contains("you can offer trades on your own turn"));
    assert!(text.contains("never played"));
}

#[test]
fn looking_around_in_the_main_phase() {
    let mut game = ada_and_bots(3);
    assert!(advance(&mut game, |g| {
        let s = g.turn_state().unwrap();
        s.phase == Phase::Roll && s.current == ADA
    }));
    let script = "r\nhand\ns\nb\nboard corners\nboard sides\ncosts\nhelp\nlog 3\nrelvars\nquery building\nquery HAND\nquery charter\nquery game\nquery nothing\nm\nq\n";
    let (_, game, text) = run(game, script);
    assert!(text.contains("Ada rolled"), "{text}");
    assert!(text.contains("Ada's hand:"));
    assert!(text.contains("bank rates:"));
    assert!(text.contains("charter deck:"));
    assert!(text.contains("Terrain → resource"));
    assert!(text.contains("2 grain, 3 copper"));
    assert!(text.contains("Looking around"));
    assert!(text.contains("The game is 27 relvars"));
    assert!(text.contains("BUILDING (6 tuples, degree 3)"));
    assert!(text.contains("no relvar called NOTHING"));
    // Only Ada's hand is shown, and the generator state is projected away.
    let hand_table = text.split("HAND (").nth(1).unwrap();
    let hand_rows = hand_table.split("└").next().unwrap();
    assert!(
        hand_rows
            .lines()
            .skip(4)
            .all(|l| l.trim_start_matches('│').trim().starts_with('0'))
    );
    let game_table = text
        .split("GAME (")
        .nth(1)
        .unwrap()
        .split('└')
        .next()
        .unwrap();
    assert!(!game_table.contains("rng"));
    assert!(text.contains("end the turn"));
    let s = game.turn_state().unwrap();
    assert_ne!(s.phase, Phase::Roll, "Ada rolled");
}

#[test]
fn bank_trades_and_building_from_the_prompt() {
    // Find a seed where Ada, in her main phase, can trade with the bank.
    for seed in 0..40 {
        let mut game = ada_and_bots(seed);
        let found = advance(&mut game, |g| {
            let s = g.turn_state().unwrap();
            s.phase == Phase::Main
                && s.current == ADA
                && g.legal_actions(ADA)
                    .unwrap()
                    .iter()
                    .any(|a| matches!(a, Action::BankTrade { .. }))
        });
        if !found {
            continue;
        }
        let Some(Action::BankTrade { give, get }) = game
            .legal_actions(ADA)
            .unwrap()
            .into_iter()
            .find(|a| matches!(a, Action::BankTrade { .. }))
        else {
            unreachable!()
        };
        let before = game.hand(ADA).unwrap();
        let rate = game.trade_rate(ADA, give).unwrap();
        let script = format!(
            "trade {give} for {give}\ntrade {} for {}\nq\n",
            &give.name()[..3],
            get
        );
        let (_, game, text) = run(game, &script);
        assert!(
            text.contains("trade one resource for a different one"),
            "{text}"
        );
        let after = game.hand(ADA).unwrap();
        assert_eq!(after[give], before[give] - rate);
        assert_eq!(after[get], before[get] + 1);
        return;
    }
    panic!("no seed gave Ada a bank trade");
}

/// A game where Ada (seat 0) is in her main phase holding at least one card
/// that `other` does not need, and `other` holds a card too.
fn main_phase_with_cards(
    seats: &dyn Fn() -> Vec<Seat>,
    other: PlayerId,
) -> (Memory, Resource, Resource) {
    for seed in 0..60 {
        let mut game = new_game(seed, seats());
        let ok = advance(&mut game, |g| {
            let s = g.turn_state().unwrap();
            if s.phase != Phase::Main || s.current != ADA {
                return false;
            }
            let (a, b) = (g.hand(ADA).unwrap(), g.hand(other).unwrap());
            Resource::ALL.iter().any(|&r| a[r] > 0) && Resource::ALL.iter().any(|&r| b[r] > 0)
        });
        if ok {
            let (a, b) = (game.hand(ADA).unwrap(), game.hand(other).unwrap());
            let give = Resource::ALL.into_iter().find(|&r| a[r] > 0).unwrap();
            let get = Resource::ALL.into_iter().find(|&r| b[r] > 0).unwrap();
            return (game, give, get);
        }
    }
    panic!("no suitable seed");
}

#[test]
fn offers_to_a_bot_follow_its_answer() {
    let (game, give, get) = main_phase_with_cards(
        &|| vec![Seat::human("Ada"), Seat::bot("Rook"), Seat::bot("Wren")],
        PlayerId(1),
    );
    let (g1, b1) = (Bundle::of(give, 1), Bundle::of(get, 1));
    let expected = bot::accepts_trade(&game, PlayerId(1), ADA, &g1, &b1).unwrap();
    let (ada0, rook0) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    let script = format!(
        "offer rook 1 {give} for 1 {get}\noffer Ada 1 {give} for 1 {get}\noffer Zed 1 {give} for 1 {get}\noffer Rook 30 {give} for 1 {get}\nq\n"
    );
    let (_, game, text) = run(game, &script);
    assert!(text.contains("you cannot trade with yourself"), "{text}");
    assert!(text.contains("there is no player \"zed\""));
    assert!(text.contains("you cannot give"));
    let (ada1, rook1) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    if expected {
        assert!(text.contains("Rook accepts."));
        assert_eq!(ada1.total(), ada0.total());
        assert_eq!(rook1.total(), rook0.total());
        let mut ada_expected = ada0;
        ada_expected[give] -= 1;
        ada_expected[get] += 1;
        assert_eq!(ada1, ada_expected);
    } else {
        assert!(text.contains("Rook declines."));
        assert_eq!((ada1, rook1), (ada0, rook0));
    }
}

#[test]
fn offers_between_humans_ask_the_other_human() {
    let seats = || vec![Seat::human("Ada"), Seat::human("Bob")];
    let (game, give, get) = main_phase_with_cards(&seats, PlayerId(1));
    let (ada0, bob0) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    // Bob first refuses, then accepts.
    let script =
        format!("offer bob 1 {give} for 1 {get}\nn\noffer 1 1 {give} for 1 {get}\nyes\nq\n");
    let (_, game, text) = run(game, &script);
    assert!(text.contains("Bob: Ada offers you"), "{text}");
    assert!(text.contains("Bob declines."));
    assert!(text.contains("Bob accepts."));
    let (ada1, bob1) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    let mut ada_expected = ada0;
    ada_expected[give] -= 1;
    ada_expected[get] += 1;
    let mut bob_expected = bob0;
    bob_expected[get] -= 1;
    bob_expected[give] += 1;
    assert_eq!(ada1, ada_expected);
    assert_eq!(bob1, bob_expected);
}

#[test]
fn hotseat_announces_each_hand_over_and_hides_the_other_hand() {
    let game = new_game(2, vec![Seat::human("Ada"), Seat::human("Bob")]);
    let (outcome, game, text) = run(game, "1\n1\nhand\n1\n1\n1\n1\n1\n1\nhand\nq\n");
    assert_eq!(outcome, Outcome::Quit);
    assert!(text.contains("Ada's move — pass the keyboard"), "{text}");
    assert!(text.contains("Bob's move — pass the keyboard"));
    assert!(text.contains("[Bob · setup outpost]>"));
    // Setup ends with Ada to roll; each 'hand' shows the prompting player only.
    assert_eq!(game.turn_state().unwrap().phase, Phase::Roll);
    assert!(text.contains("Bob's hand:"));
    assert!(text.contains("Ada's hand:"));
}

#[test]
fn moving_the_storm_from_the_prompt() {
    for seed in 0..80 {
        let mut game = ada_and_bots(seed);
        if !advance(&mut game, |g| {
            let s = g.turn_state().unwrap();
            s.phase == Phase::MoveStorm && s.current == ADA
        }) {
            continue;
        }
        let storm = game.storm().unwrap();
        let target = game
            .legal_actions(ADA)
            .unwrap()
            .into_iter()
            .find_map(|a| match a {
                Action::MoveStorm { tile, victim } => Some((tile, victim)),
                _ => None,
            })
            .unwrap();
        let mut script = format!("storm {storm}\nstorm {}", target.0);
        if let Some(v) = target.1 {
            script = format!("{script} {}", v.0);
        }
        script.push_str("\nq\n");
        let (_, game, text) = run(game, &script);
        assert!(
            text.contains('✗'),
            "moving onto the storm's own hex is refused: {text}"
        );
        assert_eq!(game.storm().unwrap(), target.0, "{text}");
        assert!(text.contains(&format!("the storm moves to hex {}", target.0)));
        return;
    }
    panic!("no seed put Ada in charge of the storm");
}

#[test]
fn end_of_input_ends_the_session() {
    let (outcome, _, text) = run(ada_and_bots(4), "board\n");
    assert_eq!(outcome, Outcome::InputClosed);
    assert!(text.contains("not saved"));
}

#[test]
fn colour_output_uses_escape_codes_that_strip_to_the_plain_text() {
    let script = "board\nhand\nq\n";
    let opts = |color| Options {
        style: if color {
            isles_cli::render::Style::COLOR
        } else {
            isles_cli::render::Style::PLAIN
        },
        echo: true,
        ..Options::default()
    };
    let text = |color| {
        let mut s = Session::new(
            ada_and_bots(6),
            Cursor::new(script),
            Vec::new(),
            opts(color),
        )
        .unwrap();
        s.intro().unwrap();
        s.run().unwrap();
        String::from_utf8(s.into_parts().1).unwrap()
    };
    let (coloured, plain) = (text(true), text(false));
    assert!(coloured.contains("\x1b["));
    assert!(!plain.contains('\x1b'));
    assert_eq!(strip_ansi(&coloured), plain);
}

#[test]
fn a_human_playing_many_turns_by_move_numbers_never_crashes() {
    // Always pick the last listed move (usually "end the turn"), with a
    // discard or storm move when one is due: the game keeps going.
    let mut script = String::new();
    for _ in 0..300 {
        script.push_str("m\n1\n");
    }
    script.push_str("s\nq\n");
    let (outcome, game, text) = run(ada_and_bots(9), &script);
    assert!(matches!(outcome, Outcome::Quit | Outcome::Won(_)), "{text}");
    assert!(game.turn_state().unwrap().turn > 3, "{text}");
}
