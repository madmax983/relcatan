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
    run_bytes(game, script.as_bytes())
}

/// [`run`] with raw input bytes (which need not be UTF-8).
fn run_bytes(game: Memory, script: &[u8]) -> (Outcome, Memory, String) {
    run_with(
        game,
        script,
        Options {
            echo: true,
            ..Options::default()
        },
    )
}

fn run_with(game: Memory, script: &[u8], opts: Options) -> (Outcome, Memory, String) {
    let mut session = Session::new(game, Cursor::new(script.to_vec()), Vec::new(), opts).unwrap();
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
    let script = format!("build outpost 20\nbuild causeway {side}\nmoves\nboard\nq\n");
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
    let script = "r\nhand\ns\nb\nboard corners\nboard sides\ncosts\nhelp\nlog 3\nrelvars\nquery building\nquery HAND\nquery KNOWN\nquery charter\nquery game\nquery nothing\nm\nq\n";
    let (_, game, text) = run(game, script);
    assert!(text.contains("Ada rolled"), "{text}");
    assert!(text.contains("Ada's hand:"));
    assert!(text.contains("bank rates:"));
    assert!(text.contains("charter deck:"));
    assert!(text.contains("Terrain → resource"));
    assert!(text.contains("2 grain, 3 copper"));
    assert!(text.contains("Looking around"));
    assert!(text.contains("The game is 32 relvars"));
    assert!(text.contains("BUILDING (6 tuples, degree 3)"));
    assert!(text.contains("no relvar called NOTHING"));
    // What the table knows of every hand is public: all of it is shown.
    assert!(text.contains("KNOWN (15 tuples, degree 4)"), "{text}");
    assert!(text.contains("What the table knows of each hand"), "{text}");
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
    assert!(!game_table.contains("seed"));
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
    assert!(
        text.contains(&format!("Ada offers Rook 1 {give} for 1 {get}")),
        "{text}"
    );
    assert!(text.contains("you cannot trade with yourself"), "{text}");
    assert!(text.contains("there is no player \"zed\""));
    assert!(text.contains("you cannot give"));
    assert_eq!(game.offers_made().unwrap(), vec![PlayerId(1)]);
    let (ada1, rook1) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    if expected {
        assert!(text.contains("Rook accepts Ada's offer"), "{text}");
        assert_eq!(ada1.total(), ada0.total());
        assert_eq!(rook1.total(), rook0.total());
        let mut ada_expected = ada0;
        ada_expected[give] -= 1;
        ada_expected[get] += 1;
        assert_eq!(ada1, ada_expected);
    } else {
        assert!(text.contains("Rook declines Ada's offer"), "{text}");
        assert_eq!((ada1, rook1), (ada0, rook0));
    }
}

#[test]
fn offers_between_humans_ask_the_other_human() {
    let seats = || vec![Seat::human("Ada"), Seat::human("Bob")];
    let (game, give, get) = main_phase_with_cards(&seats, PlayerId(1));
    let (ada0, bob0) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    // Bob first declines, then accepts an offer that names nobody: with one
    // other player, it goes to him. Every hand-over waits for Enter: to
    // Ada, to Bob to answer, back to Ada, and so on.
    let script = format!(
        "\noffer bob 1 {give} for 1 {get}\n\nn\n\noffer 1 {give} for 1 {get}\n\nyes\n\nq\n"
    );
    let (_, game, text) = run(game, &script);
    let question = text.find("Bob: Ada offers you").expect(&text);
    let handover = text.find("Bob's move — pass the keyboard").unwrap();
    assert!(
        handover < question,
        "Bob answers after the hand-over: {text}"
    );
    assert!(text.contains("Accept? (y/n)"), "{text}");
    assert!(
        text.find("Bob accepts Ada's offer") > text.find("yes\n"),
        "accepted only once Bob says so: {text}"
    );
    assert!(text.contains("Bob declines Ada's offer"), "{text}");
    // The keyboard goes back to Ada after each answer.
    assert_eq!(
        text.matches("Ada's move — pass the keyboard").count(),
        3,
        "{text}"
    );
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
    // Each hand-over waits for Enter (an empty line).
    let (outcome, game, text) = run(game, "\n1\n1\n\nhand\n1\n1\n1\n1\n\n1\n1\nhand\nq\n");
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
            let name = &game.players().unwrap()[usize::try_from(v.0).unwrap()].name;
            script = format!("{script} {name}");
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

// ---- hidden information ------------------------------------------------------

#[test]
fn query_cannot_reveal_the_deck_or_the_seed() {
    const SEED: u64 = 987_654_321;
    let mut game = ada_and_bots(SEED);
    assert!(advance(&mut game, |g| {
        let s = g.turn_state().unwrap();
        s.phase == Phase::Roll && s.current == ADA
    }));
    let deck = game.deck_size().unwrap();
    assert!(deck > 0);
    let (_, _, text) = run(game, "query deck\nquery GAME\nquery charter\nlog 500\nq\n");
    // The intro does not print the seed while a human plays.
    assert!(!text.lines().next().unwrap().contains("seed"), "{text}");
    assert!(!text.contains(&SEED.to_string()), "{text}");
    // DECK shows no tuple at all: card ids and positions would give away
    // what is in it and in which order.
    let deck_table = text.split("DECK (").nth(1).unwrap();
    assert!(deck_table.starts_with("0 tuples"), "{deck_table}");
    let deck_rows = deck_table.split('└').next().unwrap();
    assert_eq!(deck_rows.lines().filter(|l| l.starts_with('│')).count(), 1);
    assert!(text.contains(&format!("{deck} charters are left in the deck")));
    // GAME keeps the turn but neither the generator nor the seed.
    let game_table = text.split("GAME (").nth(1).unwrap();
    let game_table = game_table.split('└').next().unwrap();
    assert!(game_table.contains("phase"));
    assert!(!game_table.contains("seed") && !game_table.contains("rng"));
    // No charter's kind is known yet.
    assert!(text.contains("CHARTER (0 tuples"), "{text}");
}

#[test]
fn the_seed_is_shown_when_the_game_ends() {
    let mut game = ada_and_bots(31);
    assert!(advance(&mut game, |g| g.turn_state().unwrap().turn >= 2));
    let opts = Options {
        echo: true,
        max_turns: Some(1),
        ..Options::default()
    };
    let (outcome, _, text) = run_with(game, b"", opts);
    assert_eq!(outcome, Outcome::TurnLimit);
    let (intro, end) = text.split_once("Final scores").unwrap();
    assert!(!intro.contains("seed"), "{intro}");
    assert!(end.contains("This game's seed was 31"), "{end}");
}

// ---- hotseat -------------------------------------------------------------------

/// Ada and Bob (both human) with Bob about to roll.
fn bob_to_roll() -> Memory {
    let mut game = new_game(2, vec![Seat::human("Ada"), Seat::human("Bob")]);
    assert!(advance(&mut game, |g| {
        let s = g.turn_state().unwrap();
        s.phase == Phase::Roll && s.current == PlayerId(1)
    }));
    game
}

#[test]
fn a_hand_over_waits_for_enter_before_showing_anything_private() {
    // The input ends while waiting: nothing of Bob's is shown, and the
    // session ends as at any end of input.
    let (outcome, _, text) = run(bob_to_roll(), "");
    assert_eq!(outcome, Outcome::InputClosed);
    let banner = text.find("Bob's move — pass the keyboard").unwrap();
    let wait = text
        .find("press Enter when Bob is at the keyboard")
        .unwrap();
    assert!(banner < wait);
    assert!(!text.contains("Bob's hand"), "{text}");
    assert!(!text.contains("[Bob ·"), "no prompt before Enter: {text}");
    assert!(text.contains("not saved"));
    // With Enter, Bob's hand follows the wait.
    let (_, _, text) = run(bob_to_roll(), "\nq\n");
    let wait = text.find("press Enter when Bob").unwrap();
    let hand = text.find("Bob's hand").unwrap();
    assert!(wait < hand, "{text}");
}

// ---- trades ----------------------------------------------------------------------

/// Ada (human) in her main phase with a card, and Bob (human) lacking
/// some resource Ada might ask for.
fn ada_and_bob_trading() -> (Memory, Resource, Resource) {
    let seats = || vec![Seat::human("Ada"), Seat::human("Bob")];
    for seed in 0..80 {
        let mut game = new_game(seed, seats());
        let ok = advance(&mut game, |g| {
            let s = g.turn_state().unwrap();
            if s.phase != Phase::Main || s.current != ADA {
                return false;
            }
            let (a, b) = (g.hand(ADA).unwrap(), g.hand(PlayerId(1)).unwrap());
            Resource::ALL.iter().any(|&r| a[r] > 0) && Resource::ALL.iter().any(|&r| b[r] == 0)
        });
        if ok {
            let (a, b) = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
            let give = Resource::ALL.into_iter().find(|&r| a[r] > 0).unwrap();
            let lacking = Resource::ALL
                .into_iter()
                .find(|&r| b[r] == 0 && r != give)
                .unwrap();
            return (game, give, lacking);
        }
    }
    panic!("no suitable seed");
}

#[test]
fn offers_to_a_human_never_show_their_hand() {
    let (game, give, lacking) = ada_and_bob_trading();
    let hands = (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap());
    // Enter for Ada; the offer; Enter for Bob; Enter to decline; Enter for
    // Ada; a malformed offer; quit.
    let script =
        format!("\noffer bob 1 {give} for 1 {lacking}\n\n\n\noffer bob 1 {give} for 1 {give}\nq\n");
    let (_, game, text) = run(game, &script);
    // The offer is made, and nothing tells Ada whether Bob can pay.
    let made = text
        .find(&format!("Ada offers Bob 1 {give} for 1 {lacking}"))
        .expect(&text);
    let (before_bob, rest) = text.split_at(text.find("Bob's move — pass the keyboard").unwrap());
    assert!(made < before_bob.len(), "{text}");
    assert!(!before_bob.contains("Bob's hand"), "{text}");
    assert!(!before_bob.contains("cannot pay"), "{text}");
    // Only once Bob has the keyboard is he told he cannot pay, and he may
    // only decline (he is never asked to accept).
    let (bobs_turn, after) = rest.split_at(rest.find("Ada's move — pass the keyboard").unwrap());
    assert!(
        bobs_turn.contains("You cannot pay that, so you can only decline."),
        "{text}"
    );
    assert!(
        bobs_turn.find("press Enter when Bob") < bobs_turn.find("Bob's hand"),
        "{text}"
    );
    assert!(!text.contains("Accept?"), "{text}");
    assert!(bobs_turn.contains("Bob declines Ada's offer"), "{text}");
    assert!(
        !after.contains("Bob's hand") && !after.contains("cannot pay"),
        "{text}"
    );
    assert!(
        after.contains("a resource cannot be on both sides of a trade"),
        "{text}"
    );
    assert!(!text.contains("not enough resources"), "{text}");
    assert_eq!(
        (game.hand(ADA).unwrap(), game.hand(PlayerId(1)).unwrap()),
        hands
    );
}

/// Regression: `q` at the "press Enter to decline" prompt declined the
/// offer instead of quitting, unlike every other prompt.
#[test]
fn quit_at_a_forced_decline_quits_and_leaves_the_offer_pending() {
    let (game, give, lacking) = ada_and_bob_trading();
    let script = format!("\noffer bob 1 {give} for 1 {lacking}\n\nq\n");
    let (_, game, text) = run(game, &script);
    assert!(text.contains("You cannot pay that"), "{text}");
    assert!(!text.contains("Bob declines"), "{text}");
    assert_eq!(phase(&game), Phase::Offer, "{text}");
    assert!(game.offer().unwrap().is_some());
}

/// Ada (human, seat 0) with bots, at the moment a bot's offer to her waits
/// for her answer.
fn a_bot_offers_to_ada() -> Memory {
    for seed in 0..80 {
        let mut game = ada_and_bots(seed);
        let found = advance(&mut game, |g| {
            phase(g) == Phase::Offer
                && g.offer().unwrap().is_some_and(|o| o.responder == ADA)
                && g.legal_actions(ADA).unwrap().contains(&Action::AcceptTrade)
        });
        if found {
            return game;
        }
    }
    panic!("no bot ever offered Ada a trade she could pay for");
}

#[test]
fn a_bots_offer_asks_the_human() {
    let game = a_bot_offers_to_ada();
    let offer = game.offer().unwrap().unwrap();
    let proposer = ["Ada", "Rook", "Wren"][usize::try_from(offer.proposer.0).unwrap()];
    // An answer that is neither yes nor no is asked again.
    let (_, _, text) = run(game, "maybe\ny\nq\n");
    assert!(
        text.contains(&format!("Ada: {proposer} offers you")),
        "{text}"
    );
    assert!(text.contains("Ada's hand:"), "{text}");
    assert_eq!(text.matches("Accept? (y/n)").count(), 2, "{text}");
    assert!(text.contains("answer y to accept"), "{text}");
    assert!(
        text.contains(&format!("Ada accepts {proposer}'s offer")),
        "{text}"
    );
    // The cards move at once. (Ada's hand is not compared at the end: the
    // bots play on, and their rolls can pay her.)
    let accepted = text.find("accepts").unwrap();
    assert!(
        text[accepted..].contains(&format!("{proposer} gave Ada "))
            && text[accepted..].contains(&format!("Ada gave {proposer} ")),
        "{text}"
    );
    // Declining changes nothing; quitting leaves the offer pending.
    let (_, _, text) = run(a_bot_offers_to_ada(), "n\nq\n");
    assert!(
        text.contains(&format!("Ada declines {proposer}'s offer")),
        "{text}"
    );
    let declined = &text[text.find("declines").unwrap()..];
    let until_roll = &declined[..declined.find("rolled").unwrap_or(declined.len())];
    assert!(!until_roll.contains(" gave "), "{text}");
    let (outcome, after, _) = run(a_bot_offers_to_ada(), "q\n");
    assert_eq!(outcome, Outcome::Quit);
    assert_eq!(phase(&after), Phase::Offer);
}

#[test]
fn an_offer_starting_with_a_count_is_not_sent_to_a_seat_number() {
    let (game, give, get) = main_phase_with_cards(
        &|| vec![Seat::human("Ada"), Seat::bot("Rook"), Seat::bot("Wren")],
        PlayerId(1),
    );
    let hands = game.hand(ADA).unwrap();
    // "1" is a count here, not seat 1 (Rook) or anyone else.
    let script = format!("offer 1 {give} for 1 {get}\noffer 2 1 {give} for 1 {get}\nq\n");
    let (_, game, text) = run(game, &script);
    assert!(text.contains("offer to whom?"), "{text}");
    assert!(text.contains("players: Rook, Wren"), "{text}");
    assert!(
        !text.contains("accepts") && !text.contains("declines"),
        "{text}"
    );
    assert_eq!(game.hand(ADA).unwrap(), hands);
}

#[test]
fn bank_trades_take_counts_at_the_players_rate() {
    for seed in 0..200 {
        let mut game = ada_and_bots(seed);
        let pick = std::cell::Cell::new(None);
        let found = advance(&mut game, |g| {
            let s = g.turn_state().unwrap();
            if s.phase != Phase::Main || s.current != ADA {
                return false;
            }
            let (hand, bank) = (g.hand(ADA).unwrap(), g.bank().unwrap());
            for give in Resource::ALL {
                let rate = g.trade_rate(ADA, give).unwrap();
                if hand[give] >= 2 * rate
                    && let Some(get) = Resource::ALL
                        .into_iter()
                        .find(|&r| r != give && bank[r] >= 2)
                {
                    pick.set(Some((give, get, rate)));
                    return true;
                }
            }
            false
        });
        let Some((give, get, rate)) = pick.get().filter(|_| found) else {
            continue;
        };
        let before = game.hand(ADA).unwrap();
        let script = format!(
            "trade {} {give} for 1 {get}\ntrade {} {give} for 2 {get}\nq\n",
            rate + 1,
            2 * rate
        );
        let (_, game, text) = run(game, &script);
        assert!(
            text.contains(&format!("your bank rate for {give} is {rate}:1")),
            "{text}"
        );
        let after = game.hand(ADA).unwrap();
        assert_eq!(after[give], before[give] - 2 * rate, "{text}");
        assert_eq!(after[get], before[get] + 2, "{text}");
        return;
    }
    panic!("no seed gave Ada two bank trades");
}

// ---- input -------------------------------------------------------------------------

#[test]
fn input_that_is_not_utf8_is_refused_not_fatal() {
    let script: &[u8] = b"\xff\xfe board\nhand\nq\n";
    let (outcome, _, text) = run_bytes(ada_and_bots(4), script);
    assert_eq!(outcome, Outcome::Quit, "{text}");
    assert!(text.contains("unknown command"), "{text}");
    assert!(text.contains("hand:"), "{text}");
}

#[test]
fn moves_all_lists_every_move() {
    let (_, _, text) = run(ada_and_bots(5), "moves\nmoves all\nq\n");
    let (short, all) = text.split_once("]> moves all").unwrap();
    assert!(
        short.contains("… and 14 more: type 'moves all' to list every one"),
        "{short}"
    );
    assert!(!short.contains("  54. "));
    assert!(all.contains("  54. "), "{all}");
    assert!(!all.contains("more: type"));
}

#[test]
fn the_roll_hint_drops_charters_once_one_was_played() {
    // A game where Ada, about to roll, may play a charter first.
    let ready = |g: &Memory| {
        let s = g.turn_state().unwrap();
        s.phase == Phase::Roll
            && s.current == ADA
            && g.legal_actions(ADA).unwrap().iter().any(|a| {
                matches!(
                    a,
                    Action::PlayWarden
                        | Action::PlaySurveyor
                        | Action::PlayBounty(..)
                        | Action::PlayDecree(_)
                )
            })
    };
    for seed in 0..200 {
        let mut probe = ada_and_bots(seed);
        if !advance(&mut probe, ready) {
            continue;
        }
        // Script the charter, then whatever it asks for, by move numbers.
        let mut picks = Vec::new();
        let legal = probe.legal_actions(ADA).unwrap();
        let k = legal
            .iter()
            .position(|a| {
                matches!(
                    a,
                    Action::PlayWarden
                        | Action::PlaySurveyor
                        | Action::PlayBounty(..)
                        | Action::PlayDecree(_)
                )
            })
            .unwrap();
        probe.apply(ADA, &legal[k]).unwrap();
        picks.push(k + 1);
        while phase(&probe) != Phase::Roll {
            probe
                .apply(ADA, &probe.legal_actions(ADA).unwrap()[0])
                .unwrap();
            picks.push(1);
        }
        if picks.len() == 1 {
            continue; // the phase never left the roll: no new hint
        }
        let mut game = ada_and_bots(seed);
        assert!(advance(&mut game, ready));
        let mut script = picks
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        script.push_str("\nq\n");
        let (_, _, text) = run(game, &script);
        let (before, after) = text.split_once("played a").unwrap();
        assert!(
            before.contains("roll (r), or play a charter first"),
            "{text}"
        );
        assert!(after.contains("Ada: roll (r)\n"), "{text}");
        assert!(!after.contains("or play a charter"), "{text}");
        return;
    }
    panic!("no seed let Ada play a charter before rolling");
}
