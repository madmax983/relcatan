//! The window's rules, played without a window: whose move it is, hidden
//! information, clicks, buttons and keys.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::time::Duration;

use isles::{Action, Bundle, Config, Game, Offer, Phase, PlayerId, Resource, Seat};
use isles_gui::geometry::Spot;
use isles_gui::moves::{BuildMode, Moves};
use isles_gui::table::{
    Command, LineKind, LogLine, Mover, Options, Screen, Table, TradeNews, shortcut,
};
use isles_gui::trade::Side;
use relvar::InMemoryEngine;

const YOU: PlayerId = PlayerId(0);

fn table(seed: u64, seats: Vec<Seat>) -> Table<InMemoryEngine> {
    let game = Game::new_in_memory(&Config { seed, seats }).unwrap();
    Table::new(game, Options::default()).unwrap()
}

fn solo(seed: u64) -> Table<InMemoryEngine> {
    table(
        seed,
        vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
    )
}

/// Plays bots until a human may move (or the game ends).
fn bots(t: &mut Table<InMemoryEngine>) {
    for _ in 0..2000 {
        if !t.step_bot().unwrap() {
            return;
        }
    }
    panic!("the bots never stopped");
}

/// The first spot a click may choose now.
fn first_spot<E: relvar::StorageEngine>(t: &Table<E>) -> Option<Spot> {
    let c = t.snapshot().unwrap().clickable;
    c.corners
        .first()
        .map(|v| Spot::Corner(*v))
        .or_else(|| c.sides.first().map(|e| Spot::Side(*e)))
        .or_else(|| c.hexes.first().map(|h| Spot::Hex(*h)))
}

/// The offered corner touching the most pips (the best place to settle).
fn best_corner<E: relvar::StorageEngine>(t: &Table<E>) -> Option<Spot> {
    let s = t.snapshot().unwrap();
    s.clickable
        .corners
        .iter()
        .max_by_key(|v| {
            s.board
                .hexes
                .iter()
                .filter(|h| h.corners.contains(v))
                .map(|h| h.token.map_or(0, isles::board::pips))
                .sum::<u32>()
        })
        .map(|v| Spot::Corner(*v))
}

/// Plays the setup for every seat, the human by clicking.
fn setup(t: &mut Table<InMemoryEngine>) {
    for _ in 0..40 {
        bots(t);
        let phase = t.game().turn_state().unwrap().phase;
        if !matches!(phase, Phase::SetupOutpost | Phase::SetupCauseway) {
            return;
        }
        let spot = best_corner(t)
            .or_else(|| first_spot(t))
            .expect("setup offers a spot");
        t.click(spot).unwrap();
    }
}

#[test]
fn a_new_game_waits_for_the_human_to_place_an_outpost() {
    let t = solo(3);
    assert_eq!(t.screen().unwrap(), Screen::Board);
    assert_eq!(t.mover().unwrap(), Some(Mover::Human(YOU)));
    assert_eq!(t.actor().unwrap(), Some(YOU));
    assert_eq!(t.viewer().unwrap(), Some(YOU));
    assert!(!t.reveal().unwrap());
    assert_eq!(t.bot_due().unwrap(), None);
    let s = t.snapshot().unwrap();
    let legal: BTreeSet<_> = t
        .game()
        .legal_actions(YOU)
        .unwrap()
        .into_iter()
        .filter_map(|a| match a {
            Action::BuildOutpost(v) => Some(v),
            _ => None,
        })
        .collect();
    assert_eq!(s.clickable.corners, legal);
    assert!(s.clickable.sides.is_empty() && s.clickable.hexes.is_empty());
    assert_eq!(s.seed, None, "the seed stays hidden while a human plays");
    assert!(s.hint.contains("corner"));
    assert_eq!(s.hand.as_ref().map(|h| h.player), Some(YOU));
    assert_eq!(s.seats.len(), 3);
    assert_eq!(s.seats[0].points, "0");
    assert_eq!(s.seats[1].points, "0+");
    assert_eq!(s.name(PlayerId(1)), "Rook");
    assert_eq!(s.name(PlayerId(9)), "player 9");
    assert!(
        s.log
            .iter()
            .any(|(line, _, _)| line.contains("setup begins"))
    );
}

#[test]
fn clicking_a_highlighted_corner_builds_and_other_clicks_do_nothing() {
    let mut t = solo(3);
    let s = t.snapshot().unwrap();
    let corner = *s.clickable.corners.first().unwrap();
    t.click(Spot::Side(isles::EdgeId(0))).unwrap();
    t.click(Spot::Hex(isles::TileId(0))).unwrap();
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::SetupOutpost);
    t.click(Spot::Corner(corner)).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.phase, Phase::SetupCauseway);
    assert_eq!(s.board.buildings.get(&corner).map(|b| b.0), Some(YOU));
    assert!(s.clickable.corners.is_empty());
    assert!(!s.clickable.sides.is_empty());
    let (line, who, _) = s.log.last().unwrap();
    assert!(line.starts_with("You built an outpost"), "{line}");
    assert_eq!(*who, Some(YOU));
}

#[test]
fn bots_move_one_at_a_time_until_the_human_is_due() {
    let mut t = solo(4);
    assert!(
        !t.step_bot().unwrap(),
        "no bot moves while the human is due"
    );
    let corner = *t.snapshot().unwrap().clickable.corners.first().unwrap();
    t.click(Spot::Corner(corner)).unwrap();
    let side = *t.snapshot().unwrap().clickable.sides.first().unwrap();
    t.click(Spot::Side(side)).unwrap();
    assert_eq!(t.bot_due().unwrap(), Some(PlayerId(1)));
    let s = t.snapshot().unwrap();
    assert_eq!(s.actor, None);
    assert!(s.clickable.is_empty());
    assert_eq!(s.hint, "Rook is playing…");
    assert!(t.step_bot().unwrap());
    bots(&mut t);
    assert_eq!(t.actor().unwrap(), Some(YOU));
    assert_eq!(t.options().bot_delay, Duration::from_millis(600));
}

/// The human's turn as a simple player plays it: roll, build whatever the
/// build modes offer, buy charters, then end.
fn play_turn(t: &mut Table<InMemoryEngine>) {
    for _ in 0..60 {
        let Some(p) = t.actor().unwrap() else { return };
        let s = t.snapshot().unwrap();
        let m = &s.moves;
        if let Some(spot) = first_spot(t) {
            t.click(spot).unwrap();
            if let Some((_, victims)) = t.snapshot().unwrap().picks.raid {
                t.command(Command::Raid(victims[0])).unwrap();
            }
            continue;
        }
        if !m.discards.is_empty() {
            t.command(Command::DiscardAuto).unwrap();
            t.command(Command::DiscardConfirm).unwrap();
            continue;
        }
        if m.roll {
            t.command(Command::Play(Action::Roll)).unwrap();
            continue;
        }
        if let Some(mode) = [BuildMode::Citadel, BuildMode::Outpost, BuildMode::Causeway]
            .into_iter()
            .find(|mode| m.can_build(*mode))
        {
            t.command(Command::Build(mode)).unwrap();
            continue;
        }
        if m.buy_charter {
            t.command(Command::Play(Action::BuyCharter)).unwrap();
            continue;
        }
        if m.warden {
            t.command(Command::Play(Action::PlayWarden)).unwrap();
            continue;
        }
        if m.accept || m.decline {
            let answer = if m.accept {
                Action::AcceptTrade
            } else {
                Action::DeclineTrade
            };
            t.command(Command::Play(answer)).unwrap();
            continue;
        }
        if let Some(action) = s.other.first().map(|(_, a)| a.clone()) {
            t.command(Command::Play(action)).unwrap();
            continue;
        }
        assert!(m.end_turn, "{p} has nothing to do in {:?}", s.phase);
        t.command(Command::Play(Action::EndTurn)).unwrap();
    }
}

#[test]
fn a_whole_game_is_played_through_clicks_and_buttons() {
    let mut t = solo(21);
    setup(&mut t);
    for _ in 0..400 {
        bots(&mut t);
        if matches!(t.screen().unwrap(), Screen::Over(_)) {
            break;
        }
        play_turn(&mut t);
    }
    let Screen::Over(Some(winner)) = t.screen().unwrap() else {
        panic!("the game did not end");
    };
    assert_eq!(t.mover().unwrap(), None);
    assert!(t.reveal().unwrap());
    let s = t.snapshot().unwrap();
    assert!(s.seed.is_some(), "the seed is shown once the game is over");
    assert_eq!(s.hint, "The game is over.");
    let banner = s.banner.clone().unwrap();
    assert!(banner.starts_with(&s.name(winner)), "{banner}");
    assert!(
        !banner.contains('*') && !banner.contains("You wins"),
        "{banner}"
    );
    assert!(s.seats.iter().all(|r| !r.points.ends_with('+')));
    assert!(s.log.iter().any(|(l, _, _)| l.contains("win")));
    assert!(s.seats.iter().any(|r| r.player == winner));
    assert!(!s.seats.iter().any(|r| r.current));
    assert!(s.hand.is_some(), "the only human still sees their hand");
}

#[test]
fn several_humans_hand_the_keyboard_over_and_see_only_their_own_hand() {
    let mut t = table(
        8,
        vec![Seat::human("Ada"), Seat::human("Bo"), Seat::bot("Rook")],
    );
    let ada = PlayerId(0);
    let bo = PlayerId(1);
    assert_eq!(t.screen().unwrap(), Screen::Handover(ada));
    assert_eq!(t.viewer().unwrap(), None);
    assert_eq!(t.actor().unwrap(), None);
    let s = t.snapshot().unwrap();
    assert!(s.hand.is_none());
    assert!(s.clickable.is_empty());
    assert_eq!(s.hint, "Waiting for Ada.");
    // Nothing but taking the keyboard works on the hand-over screen.
    t.command(Command::Play(Action::Roll)).unwrap();
    t.click(Spot::Corner(isles::VertexId(0))).unwrap();
    assert_eq!(t.screen().unwrap(), Screen::Handover(ada));
    t.command(Command::TakeKeyboard).unwrap();
    assert_eq!(t.screen().unwrap(), Screen::Board);
    assert_eq!(t.viewer().unwrap(), Some(ada));
    assert_eq!(t.snapshot().unwrap().hand.map(|h| h.player), Some(ada));
    // Ada places her outpost and causeway; then it is Bo's turn.
    t.click(first_spot(&t).unwrap()).unwrap();
    t.click(first_spot(&t).unwrap()).unwrap();
    assert_eq!(t.screen().unwrap(), Screen::Handover(bo));
    assert!(t.snapshot().unwrap().hand.is_none());
    t.command(Command::TakeKeyboard).unwrap();
    assert_eq!(t.viewer().unwrap(), Some(bo));
    // Taking the keyboard again is harmless.
    t.command(Command::TakeKeyboard).unwrap();
    assert_eq!(t.screen().unwrap(), Screen::Board);
}

#[test]
fn private_notes_are_read_only_by_their_players() {
    let line = LogLine {
        text: "You bought a charter".to_string(),
        player: Some(YOU),
        kind: LineKind::Plain,
        private: Some((" (it is a warden)".to_string(), vec![YOU])),
    };
    assert_eq!(
        line.shown_to(Some(YOU), false),
        "You bought a charter (it is a warden)"
    );
    assert_eq!(
        line.shown_to(Some(PlayerId(1)), false),
        "You bought a charter"
    );
    assert_eq!(line.shown_to(None, false), "You bought a charter");
    assert_eq!(
        line.shown_to(None, true),
        "You bought a charter (it is a warden)"
    );
}

#[test]
fn a_bots_only_game_reveals_everything_and_stops_at_the_turn_limit() {
    let game = Game::new_in_memory(&Config {
        seed: 5,
        seats: vec![Seat::bot("Rook"), Seat::bot("Wren")],
    })
    .unwrap();
    let mut t = Table::new(
        game,
        Options {
            bot_delay: Duration::ZERO,
            max_turns: Some(3),
            saved_in: None,
        },
    )
    .unwrap();
    assert!(t.reveal().unwrap());
    assert_eq!(t.viewer().unwrap(), None);
    let s = t.snapshot().unwrap();
    assert!(s.seed.is_some(), "nobody can gain from the seed");
    assert_eq!(s.hand.map(|h| h.player), Some(PlayerId(0)));
    bots(&mut t);
    assert_eq!(t.screen().unwrap(), Screen::Over(None));
    assert_eq!(t.bot_due().unwrap(), None);
    assert!(!t.step_bot().unwrap());
    assert!(t.log().iter().any(|l| l.kind == LineKind::Turn));
    assert!(t.snapshot().unwrap().hand.is_none());
}

/// Plays the humans (taking the keyboard when it is handed to them,
/// clicking any offered spot, discarding when owed, rolling, buying
/// charters if `buy`, accepting offers they can pay, ending turns) until
/// `stop` holds, over at most `turns` turns.
fn until(
    t: &mut Table<InMemoryEngine>,
    turns: usize,
    buy: bool,
    stop: impl Fn(&Table<InMemoryEngine>) -> bool,
) -> bool {
    for _ in 0..turns * 20 {
        bots(t);
        if stop(t) {
            return true;
        }
        if let Screen::Handover(_) = t.screen().unwrap() {
            t.command(Command::TakeKeyboard).unwrap();
            continue;
        }
        let Some(_) = t.actor().unwrap() else {
            return false;
        };
        let s = t.snapshot().unwrap();
        let m = s.moves;
        if let Some(spot) = first_spot(t) {
            t.click(spot).unwrap();
            if let Some((_, victims)) = t.snapshot().unwrap().picks.raid {
                t.command(Command::Raid(victims[0])).unwrap();
            }
        } else if !m.discards.is_empty() {
            t.command(Command::DiscardAuto).unwrap();
            t.command(Command::DiscardConfirm).unwrap();
        } else if m.roll {
            t.command(Command::Play(Action::Roll)).unwrap();
        } else if buy && m.buy_charter && s.phase == Phase::Main {
            t.command(Command::Play(Action::BuyCharter)).unwrap();
        } else if m.accept {
            t.command(Command::Play(Action::AcceptTrade)).unwrap();
        } else if m.decline {
            t.command(Command::Play(Action::DeclineTrade)).unwrap();
        } else if m.end_turn {
            t.command(Command::Play(Action::EndTurn)).unwrap();
        } else if let Some((_, a)) = s.other.first() {
            t.command(Command::Play(a.clone())).unwrap();
        }
    }
    false
}

fn moves(t: &Table<InMemoryEngine>) -> Moves {
    t.moves().unwrap()
}

#[test]
fn a_discard_is_picked_card_by_card_or_for_the_player() {
    let mut t = solo(31);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| !moves(t).discards.is_empty()));
    let m = moves(&t);
    let owed = m.discard_size();
    let hand = t.game().hand(YOU).unwrap();
    let s = t.snapshot().unwrap();
    assert!(s.hint.contains(&format!("pick {owed}")));
    // Card by card: a card not held cannot be picked; one can be put back.
    let held = Resource::ALL.into_iter().find(|r| hand[*r] > 0).unwrap();
    t.command(Command::DiscardPick(held)).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.discard[held], 1);
    t.command(Command::DiscardUnpick(held)).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.discard, Bundle::EMPTY);
    if let Some(none) = Resource::ALL.into_iter().find(|r| hand[*r] == 0) {
        t.command(Command::DiscardPick(none)).unwrap();
        assert_eq!(t.snapshot().unwrap().picks.discard, Bundle::EMPTY);
    }
    // An incomplete discard is refused with a message, and nothing changes.
    t.command(Command::DiscardPick(held)).unwrap();
    if owed > 1 {
        t.command(Command::DiscardConfirm).unwrap();
        assert!(t.snapshot().unwrap().status.is_some());
        assert_eq!(t.game().hand(YOU).unwrap(), hand);
    }
    // Picked for the player: the cards held most.
    t.command(Command::DiscardAuto).unwrap();
    let picked = t.snapshot().unwrap().picks.discard;
    assert_eq!(picked.total(), owed);
    assert!(hand.covers(&picked));
    let key = shortcut("enter", &t.snapshot().unwrap()).unwrap();
    assert_eq!(key, Command::DiscardConfirm);
    t.command(key).unwrap();
    assert_eq!(t.game().hand(YOU).unwrap().total(), hand.total() - owed);
    assert!(moves(&t).discards.is_empty());
}

#[test]
fn the_bank_trades_at_the_players_rate() {
    let mut t = solo(31);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| !moves(t).bank.is_empty()
        && t.game().turn_state().unwrap().phase == Phase::Main));
    let m = moves(&t);
    let &(give, get) = m.bank.first().unwrap();
    let rate = t.game().trade_rate(YOU, give).unwrap();
    let before = t.game().hand(YOU).unwrap();
    t.command(Command::BankGet(get)).unwrap();
    assert_eq!(t.game().hand(YOU).unwrap(), before, "nothing given yet");
    t.command(Command::BankGive(give)).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.bank_give, Some(give));
    t.command(Command::BankGive(give)).unwrap();
    assert_eq!(
        t.snapshot().unwrap().picks.bank_give,
        None,
        "a second press puts it back"
    );
    t.command(Command::BankGive(give)).unwrap();
    t.command(Command::BankGet(get)).unwrap();
    let after = t.game().hand(YOU).unwrap();
    assert_eq!(after[give], before[give] - rate);
    assert_eq!(after[get], before[get] + 1);
    assert_eq!(t.snapshot().unwrap().picks.bank_give, None);
}

#[test]
fn build_modes_choose_what_board_clicks_build() {
    let mut t = solo(21);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| moves(t)
        .can_build(BuildMode::Causeway)
        && t.game().turn_state().unwrap().phase == Phase::Main));
    let s = t.snapshot().unwrap();
    assert!(
        s.clickable.is_empty(),
        "nothing is offered before a mode is chosen"
    );
    t.command(Command::Build(BuildMode::Causeway)).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.picks.mode, Some(BuildMode::Causeway));
    assert_eq!(s.clickable.sides, s.moves.causeways);
    assert!(s.clickable.corners.is_empty());
    t.command(Command::Build(BuildMode::Causeway)).unwrap();
    assert_eq!(
        t.snapshot().unwrap().picks.mode,
        None,
        "a second press puts it away"
    );
    t.command(Command::Build(BuildMode::Causeway)).unwrap();
    t.command(Command::Cancel).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.mode, None);
    t.command(Command::Build(BuildMode::Causeway)).unwrap();
    let side = *t.snapshot().unwrap().clickable.sides.first().unwrap();
    let causeways = t.snapshot().unwrap().board.causeways.len();
    t.click(Spot::Side(side)).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.board.causeways.len(), causeways + 1);
    assert_eq!(s.board.causeways.get(&side), Some(&YOU));
    assert_eq!(
        s.picks.mode.is_some(),
        s.moves.can_build(BuildMode::Causeway),
        "the mode stays while it can still build"
    );
}

#[test]
fn charters_are_bought_and_played_from_the_panel() {
    let mut t = solo(21);
    setup(&mut t);
    let playable = |t: &Table<InMemoryEngine>| {
        let m = moves(t);
        m.warden || m.surveyor || !m.bounties.is_empty() || !m.decrees.is_empty()
    };
    assert!(until(&mut t, 300, true, playable));
    let m = moves(&t);
    let cards = t.game().hand(YOU).unwrap().total();
    if !m.bounties.is_empty() {
        t.command(Command::ToggleBounty).unwrap();
        assert!(t.snapshot().unwrap().picks.bounty_open);
        let &(a, b) = m.bounties.first().unwrap();
        t.command(Command::BountyPick(a)).unwrap();
        t.command(Command::BountyPick(b)).unwrap();
        assert_eq!(t.game().hand(YOU).unwrap().total(), cards + 2);
    } else if !m.decrees.is_empty() {
        t.command(Command::ToggleDecree).unwrap();
        assert!(t.snapshot().unwrap().picks.decree_open);
        t.command(Command::ToggleDecree).unwrap();
        assert!(!t.snapshot().unwrap().picks.decree_open);
        t.command(Command::Play(Action::PlayDecree(Resource::Grain)))
            .unwrap();
        assert!(t.game().turn_state().unwrap().charter_played);
    } else if m.surveyor {
        t.command(Command::Play(Action::PlaySurveyor)).unwrap();
        assert!(t.game().turn_state().unwrap().charter_played);
    } else {
        let key = shortcut("w", &t.snapshot().unwrap()).unwrap();
        t.command(key).unwrap();
        assert_eq!(t.game().turn_state().unwrap().phase, Phase::MoveStorm);
        let s = t.snapshot().unwrap();
        assert!(!s.clickable.hexes.is_empty());
        assert!(s.hint.contains("storm"));
    }
    assert!(t.log().iter().any(|l| l.text.starts_with("You played a")));
    let bought = t
        .log()
        .iter()
        .find(|l| l.text.starts_with("You bought a charter"))
        .unwrap();
    assert!(bought.shown_to(Some(YOU), false).contains("(it is a"));
}

#[test]
fn the_storm_asks_whom_to_raid_when_several_players_are_there() {
    let mut found = false;
    for seed in 1..40 {
        let mut t = table(
            seed,
            vec![
                Seat::human("You"),
                Seat::bot("Rook"),
                Seat::bot("Wren"),
                Seat::bot("Finch"),
            ],
        );
        setup(&mut t);
        let several = |t: &Table<InMemoryEngine>| {
            moves(t)
                .storm
                .values()
                .any(|victims| victims.iter().flatten().count() > 1)
        };
        if !until(&mut t, 60, true, several) {
            continue;
        }
        let (&tile, victims) = moves(&t)
            .storm
            .iter()
            .find(|(_, v)| v.iter().flatten().count() > 1)
            .map(|(t, v)| (t, v.clone()))
            .unwrap();
        t.click(Spot::Hex(tile)).unwrap();
        let s = t.snapshot().unwrap();
        assert_eq!(s.picks.raid.as_ref().map(|r| r.0), Some(tile));
        assert!(s.clickable.hexes.is_empty(), "the hex is chosen");
        let second = victims.iter().flatten().nth(1).copied().unwrap();
        assert_eq!(shortcut("2", &s), Some(Command::Raid(second)));
        assert_eq!(shortcut("9", &s), None);
        // Regression: Esc did nothing here, though it puts away every
        // other half-made choice.
        let esc = shortcut("escape", &s);
        assert_eq!(esc, Some(Command::Cancel));
        t.command(esc.unwrap()).unwrap();
        assert!(t.snapshot().unwrap().picks.raid.is_none());
        t.click(Spot::Hex(tile)).unwrap();
        t.command(Command::Raid(second)).unwrap();
        assert_eq!(t.game().storm().unwrap(), tile);
        let raid = t
            .log()
            .iter()
            .rev()
            .find(|l| l.text.contains("raided"))
            .unwrap();
        assert!(raid.shown_to(Some(YOU), false).contains("(1 "));
        found = true;
        break;
    }
    assert!(found, "no seed reached a storm with several victims");
}

#[test]
fn keys_stand_for_the_buttons_that_are_legal_now() {
    let mut t = solo(21);
    let s = t.snapshot().unwrap();
    assert_eq!(shortcut("r", &s), None, "no roll during setup");
    assert_eq!(shortcut("escape", &s), Some(Command::Cancel));
    assert_eq!(shortcut("q", &s), None);
    setup(&mut t);
    bots(&mut t);
    let s = t.snapshot().unwrap();
    assert_eq!(shortcut("r", &s), Some(Command::Play(Action::Roll)));
    assert_eq!(shortcut("e", &s), None);
    t.command(shortcut("r", &s).unwrap()).unwrap();
    let s = t.snapshot().unwrap();
    if s.moves.discards.is_empty() && s.phase == Phase::Main {
        assert_eq!(shortcut("e", &s), Some(Command::Play(Action::EndTurn)));
        assert_eq!(
            shortcut("1", &s).is_some(),
            s.moves.can_build(BuildMode::Causeway)
        );
        assert_eq!(
            shortcut("2", &s).is_some(),
            s.moves.can_build(BuildMode::Outpost)
        );
        assert_eq!(
            shortcut("3", &s).is_some(),
            s.moves.can_build(BuildMode::Citadel)
        );
        assert_eq!(shortcut("b", &s).is_some(), s.moves.buy_charter);
        assert_eq!(shortcut("w", &s).is_some(), s.moves.warden);
        assert_eq!(shortcut("s", &s).is_some(), s.moves.surveyor);
    }
    let hotseat = table(2, vec![Seat::human("Ada"), Seat::human("Bo")]);
    let s = hotseat.snapshot().unwrap();
    // Only Space takes the keyboard: Enter also sends offers and discards,
    // and pressing it twice must not skip the hand-over.
    assert_eq!(shortcut("enter", &s), None);
    assert_eq!(shortcut("space", &s), Some(Command::TakeKeyboard));
    assert_eq!(shortcut("r", &s), None);
}

#[test]
fn a_saved_game_resumes_with_its_log() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("game");
    let config = Config {
        seed: 12,
        seats: vec![Seat::human("You"), Seat::bot("Rook")],
    };
    let game = isles_cli::app::create_saved(&dir, &config).unwrap();
    let mut t = Table::new(
        game,
        Options {
            saved_in: Some(dir.clone()),
            ..Options::default()
        },
    )
    .unwrap();
    t.click(first_spot(&t).unwrap()).unwrap();
    assert_eq!(
        t.snapshot().unwrap().saved_in,
        Some(dir.display().to_string())
    );
    drop(t);
    let t = Table::new(
        isles_cli::app::load_saved(&dir).unwrap(),
        Options::default(),
    )
    .unwrap();
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::SetupCauseway);
    assert!(
        t.log()
            .iter()
            .any(|l| l.text.starts_with("You built an outpost"))
    );
}

#[test]
fn a_trade_a_bot_offers_is_answered_with_buttons_or_keys() {
    let offered = |t: &Table<InMemoryEngine>| {
        t.actor().unwrap().is_some() && t.snapshot().unwrap().phase == Phase::Offer
    };
    let mut answered = [false; 2];
    for seed in 1..40 {
        let mut t = solo(seed);
        setup(&mut t);
        while until(&mut t, 30, false, offered) {
            let s = t.snapshot().unwrap();
            let offer = t.game().offer().unwrap().unwrap();
            assert_eq!(offer.responder, YOU);
            assert!(
                s.hint
                    .starts_with(&format!("{} offers you", s.name(offer.proposer)))
            );
            assert!(
                s.moves.accept && s.moves.decline,
                "bots offer what you can pay"
            );
            assert!(s.other.is_empty(), "answers have controls of their own");
            assert_eq!(s.offer, Some(offer));
            let toast = s.toast.clone().unwrap();
            assert_eq!(toast.news, TradeNews::Offered);
            assert!(toast.text.contains("offers you"), "{}", toast.text);
            let key = if answered[0] { "n" } else { "y" };
            let command = shortcut(key, &s).unwrap();
            let before = t.game().hand(YOU).unwrap();
            t.command(command).unwrap();
            assert_ne!(t.snapshot().unwrap().phase, Phase::Offer);
            let after = t.game().hand(YOU).unwrap();
            if key == "y" {
                assert_ne!(before, after, "accepting trades cards");
            } else {
                assert_eq!(before, after, "declining keeps the hand");
            }
            answered[usize::from(key == "n")] = true;
            if answered == [true, true] {
                return;
            }
        }
    }
    panic!("no bot offered the human a trade: {answered:?}");
}

/// The human's moment in the main phase of their turn, with `cards` cards
/// at least and every other player holding a card.
fn main_phase_with(t: &Table<InMemoryEngine>, cards: u32) -> bool {
    let s = t.snapshot().unwrap();
    s.phase == Phase::Main
        && s.actor == Some(s.current)
        && t.game().hand(s.current).unwrap().total() >= cards
        && s.seats.iter().all(|r| r.cards > 0)
}

/// Builds an offer in the panel: `give` and `get` one card at a time.
fn draft(t: &mut Table<InMemoryEngine>, with: PlayerId, give: &Bundle, get: &Bundle) {
    if t.snapshot().unwrap().picks.offer.is_none() {
        t.command(Command::ToggleOffer).unwrap();
    }
    t.command(Command::OfferTo(with)).unwrap();
    for (side, bundle) in [(Side::Give, give), (Side::Get, get)] {
        for (r, k) in bundle.iter() {
            for _ in 0..k {
                t.command(Command::OfferMore(side, r)).unwrap();
            }
        }
    }
}

fn held(t: &Table<InMemoryEngine>, p: PlayerId) -> Resource {
    let hand = t.game().hand(p).unwrap();
    Resource::ALL.into_iter().find(|r| hand[*r] > 0).unwrap()
}

/// A one-for-one the current player may offer `with`: a card they hold
/// for one the table does not know `with` to lack (the picker refuses to
/// send an offer the partner surely cannot pay).
fn payable(t: &Table<InMemoryEngine>, with: PlayerId) -> (Resource, Resource) {
    let s = t.snapshot().unwrap();
    let trading = s.trading.unwrap();
    let known = trading.partner(with).unwrap().known;
    Resource::ALL
        .into_iter()
        .filter(|g| trading.hand[*g] > 0)
        .find_map(|give| {
            Resource::ALL
                .into_iter()
                .find(|r| *r != give && known.high[*r] > 0)
                .map(|get| (give, get))
        })
        .unwrap()
}

#[test]
fn a_human_builds_an_offer_in_the_panel_and_a_bot_answers_it() {
    let mut t = solo(21);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| main_phase_with(t, 2)));
    let wren = PlayerId(2);
    let s = t.snapshot().unwrap();
    let trading = s.trading.clone().unwrap();
    assert_eq!(trading.player, YOU);
    assert_eq!(trading.left(), 3);
    let partners: Vec<PlayerId> = trading.partners.iter().map(|p| p.player).collect();
    assert_eq!(partners, [PlayerId(1), wren]);
    assert!(s.hint.contains("offer a player a trade"), "{}", s.hint);
    assert_eq!(shortcut("t", &s), Some(Command::ToggleOffer));
    assert_eq!(shortcut("enter", &s), None, "nothing to send yet");
    t.command(Command::ToggleOffer).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.offer.unwrap().with, PlayerId(1));
    t.command(Command::OfferTo(wren)).unwrap();
    t.command(Command::OfferTo(YOU)).unwrap();
    assert_eq!(
        t.snapshot().unwrap().picks.offer.unwrap().with,
        wren,
        "you cannot pick yourself"
    );
    // An unfinished offer is explained, and nothing is sent.
    t.command(Command::OfferSend).unwrap();
    assert_eq!(
        t.snapshot().unwrap().status.as_deref(),
        Some("Pick what you give.")
    );
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::Main);
    // Only held cards can be given, and a resource goes on one side only.
    let hand = t.game().hand(YOU).unwrap();
    let give = held(&t, YOU);
    let get = Resource::ALL.into_iter().find(|r| *r != give).unwrap();
    for _ in 0..=hand[give] {
        t.command(Command::OfferMore(Side::Give, give)).unwrap();
    }
    assert_eq!(
        t.snapshot().unwrap().picks.offer.unwrap().give[give],
        hand[give]
    );
    for _ in 1..hand[give] {
        t.command(Command::OfferLess(Side::Give, give)).unwrap();
    }
    t.command(Command::OfferLess(Side::Get, get)).unwrap();
    t.command(Command::OfferMore(Side::Get, give)).unwrap();
    t.command(Command::OfferMore(Side::Get, get)).unwrap();
    let s = t.snapshot().unwrap();
    let d = s.picks.offer.unwrap();
    assert_eq!((d.give, d.get), (Bundle::of(give, 1), Bundle::of(get, 1)));
    assert_eq!(shortcut("enter", &s), Some(Command::OfferSend));
    t.command(Command::OfferSend).unwrap();
    // The offer is pending: everyone sees its terms; Wren must answer.
    let s = t.snapshot().unwrap();
    assert_eq!(s.phase, Phase::Offer);
    assert_eq!(
        s.offer,
        Some(Offer {
            proposer: YOU,
            responder: wren,
            give: Bundle::of(give, 1),
            get: Bundle::of(get, 1),
        })
    );
    assert_eq!(s.picks.offer, None);
    assert_eq!(s.trading, None, "no second offer while one is pending");
    let terms = format!("You offer Wren 1 {give} for 1 {get}");
    let last = t.log().last().unwrap();
    assert_eq!(
        (last.text.as_str(), last.kind),
        (terms.as_str(), LineKind::Trade)
    );
    let toast = s.toast.clone().unwrap();
    assert_eq!(
        (toast.text.as_str(), toast.news),
        (terms.as_str(), TradeNews::Offered)
    );
    assert_eq!(toast.player, YOU);
    assert_eq!(s.hint, "Wren is considering your offer…");
    assert_eq!(t.bot_due().unwrap(), Some(wren));
    assert!(t.step_bot().unwrap());
    let s = t.snapshot().unwrap();
    assert_eq!(s.phase, Phase::Main);
    assert_eq!(s.offer, None);
    let toast = s.toast.unwrap();
    let answer = match toast.news {
        TradeNews::Accepted => "accepts",
        TradeNews::Declined => "declines",
        TradeNews::Offered => panic!("Wren did not answer"),
    };
    assert_eq!(
        toast.text,
        format!("Wren {answer} your offer of 1 {give} for 1 {get}")
    );
    assert_eq!(toast.player, wren);
    assert_eq!(s.trading.unwrap().left(), 2);
}

#[test]
fn three_offers_a_turn_then_the_control_says_why_not() {
    let mut t = solo(21);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| main_phase_with(t, 3)));
    let rook = PlayerId(1);
    let turn = t.game().turn_state().unwrap().turn;
    for made in 0..3 {
        assert_eq!(t.snapshot().unwrap().trading.unwrap().made, made);
        let (give, get) = payable(&t, rook);
        draft(&mut t, rook, &Bundle::of(give, 1), &Bundle::of(get, 1));
        t.command(Command::OfferSend).unwrap();
        assert_eq!(t.game().turn_state().unwrap().phase, Phase::Offer);
        bots(&mut t);
        assert_eq!(t.actor().unwrap(), Some(YOU));
    }
    assert_eq!(t.game().turn_state().unwrap().turn, turn, "all in one turn");
    let s = t.snapshot().unwrap();
    let trading = s.trading.clone().unwrap();
    assert_eq!(trading.left(), 0);
    assert_eq!(
        trading.blocked().as_deref(),
        Some("You have made 3 offers this turn, the most allowed.")
    );
    assert_eq!(shortcut("t", &s), None);
    t.command(Command::ToggleOffer).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.offer, None);
    // Sent anyway, the engine refuses it and the refusal is shown.
    let give = held(&t, YOU);
    let get = Resource::ALL.into_iter().find(|r| *r != give).unwrap();
    t.command(Command::Play(Action::OfferTrade {
        with: rook,
        give: Bundle::of(give, 1),
        get: Bundle::of(get, 1),
    }))
    .unwrap();
    let status = t.snapshot().unwrap().status.unwrap();
    assert!(
        status.starts_with("you have made 3 offers this turn"),
        "{status}"
    );
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::Main);
    // And the next turn starts afresh.
    t.command(Command::Play(Action::EndTurn)).unwrap();
    assert!(until(&mut t, 50, false, |t| main_phase_with(t, 1)));
    assert_eq!(t.snapshot().unwrap().trading.unwrap().left(), 3);
}

#[test]
fn a_refused_offer_is_explained_and_the_draft_kept() {
    let mut t = solo(21);
    setup(&mut t);
    assert!(until(&mut t, 200, false, |t| main_phase_with(t, 1)));
    let give = held(&t, YOU);
    let get = Resource::ALL.into_iter().find(|r| *r != give).unwrap();
    t.command(Command::Play(Action::OfferTrade {
        with: YOU,
        give: Bundle::of(give, 1),
        get: Bundle::of(get, 1),
    }))
    .unwrap();
    assert_eq!(
        t.snapshot().unwrap().status.as_deref(),
        Some("you cannot trade with yourself")
    );
    draft(
        &mut t,
        PlayerId(1),
        &Bundle::of(give, 1),
        &Bundle::of(give, 1),
    );
    let d = t.snapshot().unwrap().picks.offer.unwrap();
    assert_eq!(d.get, Bundle::EMPTY, "a resource goes on one side only");
    t.command(Command::OfferSend).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.status.as_deref(), Some("Pick what you ask for."));
    assert_eq!(s.picks.offer, Some(d), "the draft is kept");
    t.command(Command::ToggleOffer).unwrap();
    assert_eq!(
        t.snapshot().unwrap().picks.offer,
        None,
        "a second press puts it away"
    );
    t.command(Command::OfferMore(Side::Give, give)).unwrap();
    t.command(Command::OfferSend).unwrap();
    assert_eq!(
        t.snapshot().unwrap().picks.offer,
        None,
        "no draft, nothing to change"
    );
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::Main);
}

/// Sends the offer in the picker. One the table knows the partner cannot
/// pay is not sent, the picker says why, and it is then made as a move all
/// the same (the rules allow it: only an acceptance needs the cards).
fn send_even_if_unpayable(t: &mut Table<InMemoryEngine>, partner: &str) {
    t.command(Command::OfferSend).unwrap();
    if t.game().turn_state().unwrap().phase != Phase::Main {
        return;
    }
    let d = t.snapshot().unwrap().picks.offer.unwrap();
    let (r, k) = d.get.iter().next().unwrap();
    assert_eq!(
        t.snapshot().unwrap().status,
        Some(format!(
            "{partner} cannot pay {k} {r}: the table knows they hold no {r}."
        ))
    );
    t.command(Command::Play(Action::OfferTrade {
        with: d.with,
        give: d.give,
        get: d.get,
    }))
    .unwrap();
}

#[test]
fn an_offer_between_humans_hands_the_keyboard_over_and_back() {
    let mut found = false;
    for seed in 1..30 {
        let mut t = table(seed, vec![Seat::human("Ada"), Seat::human("Bo")]);
        // Ada (or Bo) offers the other something they cannot pay: a
        // resource they hold none of.
        let lacking = |t: &Table<InMemoryEngine>| {
            let s = t.snapshot().unwrap();
            let other = PlayerId(1 - s.current.0);
            let theirs = t.game().hand(other).unwrap();
            main_phase_with(t, 1) && Resource::ALL.iter().any(|r| theirs[*r] == 0)
        };
        if !until(&mut t, 100, false, lacking) {
            continue;
        }
        let me = t.snapshot().unwrap().current;
        let other = PlayerId(1 - me.0);
        let (my_name, their_name) = if me.0 == 0 {
            ("Ada", "Bo")
        } else {
            ("Bo", "Ada")
        };
        let theirs = t.game().hand(other).unwrap();
        let give = held(&t, me);
        let Some(none) = Resource::ALL
            .into_iter()
            .find(|r| *r != give && theirs[*r] == 0)
        else {
            continue;
        };
        draft(&mut t, other, &Bundle::of(give, 1), &Bundle::of(none, 1));
        send_even_if_unpayable(&mut t, their_name);
        // The keyboard goes to the responder; nothing private is shown first.
        assert_eq!(t.screen().unwrap(), Screen::Handover(other));
        let s = t.snapshot().unwrap();
        assert!(s.hand.is_none());
        assert_eq!(
            s.offer.map(|o| o.responder),
            Some(other),
            "the terms are public"
        );
        assert_eq!(
            s.hint,
            format!("Waiting for {their_name} to answer {my_name}'s offer.")
        );
        t.command(Command::TakeKeyboard).unwrap();
        let s = t.snapshot().unwrap();
        assert_eq!(s.actor, Some(other));
        assert_eq!(s.hand.as_ref().map(|h| h.player), Some(other));
        assert!(!s.moves.accept && s.moves.decline);
        assert_eq!(
            s.hint,
            format!(
                "{my_name} offers you 1 {give} for 1 {none}, but you hold no {none}: \
                 you can only decline."
            )
        );
        assert_eq!(shortcut("y", &s), None);
        // Accepting anyway is refused, and the offer stays.
        t.command(Command::Play(Action::AcceptTrade)).unwrap();
        assert!(t.snapshot().unwrap().status.is_some());
        assert_eq!(t.game().turn_state().unwrap().phase, Phase::Offer);
        t.command(shortcut("n", &t.snapshot().unwrap()).unwrap())
            .unwrap();
        // Back to the proposer, who learns the answer once at the keyboard.
        assert_eq!(t.screen().unwrap(), Screen::Handover(me));
        let toast = t.snapshot().unwrap().toast.unwrap();
        assert_eq!(toast.news, TradeNews::Declined);
        assert_eq!(
            toast.text,
            format!("{their_name} declines {my_name}'s offer of 1 {give} for 1 {none}")
        );
        t.command(Command::TakeKeyboard).unwrap();
        assert_eq!(t.actor().unwrap(), Some(me));
        // An offer they can pay is accepted, and the cards change hands.
        let want = held(&t, other);
        let give = Resource::ALL
            .into_iter()
            .find(|r| *r != want && t.game().hand(me).unwrap()[*r] > 0);
        let Some(give) = give else { continue };
        let (mine, theirs) = (t.game().hand(me).unwrap(), t.game().hand(other).unwrap());
        draft(&mut t, other, &Bundle::of(give, 1), &Bundle::of(want, 1));
        t.command(Command::OfferSend).unwrap();
        t.command(Command::TakeKeyboard).unwrap();
        let s = t.snapshot().unwrap();
        assert!(s.moves.accept);
        assert_eq!(
            s.hint,
            format!("{my_name} offers you 1 {give} for 1 {want}: accept or decline.")
        );
        t.command(shortcut("y", &s).unwrap()).unwrap();
        assert_eq!(t.game().hand(me).unwrap()[want], mine[want] + 1);
        assert_eq!(t.game().hand(other).unwrap()[give], theirs[give] + 1);
        assert_eq!(t.screen().unwrap(), Screen::Handover(me));
        assert_eq!(
            t.snapshot().unwrap().toast.unwrap().news,
            TradeNews::Accepted
        );
        let trade_lines = t.log().iter().filter(|l| l.kind == LineKind::Trade).count();
        assert_eq!(trade_lines, 6, "two offers, two answers, two transfers");
        found = true;
        break;
    }
    assert!(found, "no seed let one human offer the other a trade");
}

#[test]
fn bots_trading_with_each_other_is_shown_as_it_happens() {
    let game = Game::new_in_memory(&Config {
        seed: 7,
        seats: vec![
            Seat::bot("Rook"),
            Seat::bot("Wren"),
            Seat::bot("Heron"),
            Seat::bot("Finch"),
        ],
    })
    .unwrap();
    let mut t = Table::new(game, Options::default()).unwrap();
    let mut seen = [false; 2];
    for _ in 0..3000 {
        assert!(t.step_bot().unwrap());
        let s = t.snapshot().unwrap();
        if let Some(offer) = s.offer {
            let toast = s.toast.clone().unwrap();
            assert_eq!(toast.news, TradeNews::Offered);
            assert_eq!(toast.player, offer.proposer);
            assert_eq!(
                s.hint,
                format!(
                    "{} is considering {}'s offer…",
                    s.name(offer.responder),
                    s.name(offer.proposer)
                )
            );
            seen[0] = true;
        } else if let Some(toast) = &s.toast
            && toast.news == TradeNews::Accepted
        {
            assert!(toast.text.contains(" accepts "), "{}", toast.text);
            assert!(toast.text.contains("'s offer of "), "{}", toast.text);
            seen[1] = true;
        }
        if seen == [true, true] {
            break;
        }
    }
    assert_eq!(seen, [true, true]);
    assert!(t.log().iter().any(|l| l.kind == LineKind::Trade));
    // A new turn clears the news.
    for _ in 0..200 {
        t.step_bot().unwrap();
        if t.log().last().unwrap().kind == LineKind::Turn {
            assert_eq!(t.snapshot().unwrap().toast, None);
            return;
        }
    }
    panic!("no new turn began");
}

#[test]
fn a_saved_game_resumes_with_its_pending_offer_shown() {
    let tmp = tempfile::tempdir().unwrap();
    for seed in 1..20 {
        let dir = tmp.path().join(format!("game-{seed}"));
        let config = Config {
            seed,
            seats: vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
        };
        let mut game = isles_cli::app::create_saved(&dir, &config).unwrap();
        // Every seat played by the bot until a bot offers the human a trade.
        let mut pending = None;
        for _ in 0..5000 {
            let state = game.turn_state().unwrap();
            if state.phase == Phase::Over {
                break;
            }
            if let Some(o) = game.offer().unwrap().filter(|o| o.responder == YOU) {
                pending = Some(o);
                break;
            }
            let p = game.awaiting().unwrap()[0];
            let action = isles::bot::choose(&game, p).unwrap();
            game.apply(p, &action).unwrap();
        }
        drop(game);
        let Some(offer) = pending else { continue };
        let t = Table::new(
            isles_cli::app::load_saved(&dir).unwrap(),
            Options::default(),
        )
        .unwrap();
        let s = t.snapshot().unwrap();
        assert_eq!(s.offer, Some(offer));
        assert!(s.moves.accept || s.moves.decline);
        let toast = s.toast.clone().unwrap();
        assert_eq!(
            (toast.news, toast.player),
            (TradeNews::Offered, offer.proposer)
        );
        assert!(
            toast
                .text
                .starts_with(&format!("{} offers you ", s.name(offer.proposer))),
            "{}",
            toast.text
        );
        let last = t
            .log()
            .iter()
            .rev()
            .find(|l| l.text.contains("offers you"))
            .unwrap();
        assert_eq!(
            last.kind,
            LineKind::Trade,
            "stored trade lines are marked too"
        );
        return;
    }
    panic!("no bot offered the human a trade");
}
