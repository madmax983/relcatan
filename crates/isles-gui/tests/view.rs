//! The gpui window, driven with gpui's test platform: the board is painted,
//! simulated clicks land on the spots they aim at, keys work, the bots move
//! on their timer, the hand-over and game-over screens appear, and trades
//! are offered and answered.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use gpui::{Focusable as _, Modifiers, TestAppContext, VisualTestContext, WindowHandle, px, size};
use isles::{Action, Bundle, Config, Game, Phase, PlayerId, Resource, Seat};
use isles_gui::geometry::Spot;
use isles_gui::moves::BuildMode;
use isles_gui::table::{Command, Options, Screen, Table, TradeNews};
use isles_gui::trade::Side;
use isles_gui::view::IslesView;
use relvar::InMemoryEngine;

type View = IslesView<InMemoryEngine>;

fn open(
    cx: &mut TestAppContext,
    seats: Vec<Seat>,
    delay: Duration,
) -> (WindowHandle<View>, VisualTestContext) {
    open_sized(cx, seats, delay, size(px(1400.0), px(900.0)))
}

fn open_sized(
    cx: &mut TestAppContext,
    seats: Vec<Seat>,
    delay: Duration,
    window_size: gpui::Size<gpui::Pixels>,
) -> (WindowHandle<View>, VisualTestContext) {
    let game = Game::new_in_memory(&Config { seed: 21, seats }).unwrap();
    let table = Table::new(
        game,
        Options {
            bot_delay: delay,
            ..Options::default()
        },
    )
    .unwrap();
    let window = cx.open_window(window_size, |_, cx| IslesView::new(table, cx));
    let mut vcx = VisualTestContext::from_window(window.into(), cx);
    window
        .update(&mut vcx, |view, window, cx| {
            view.focus_handle(cx).focus(window, cx);
        })
        .unwrap();
    vcx.run_until_parked();
    (window, vcx)
}

fn read<R>(window: WindowHandle<View>, cx: &VisualTestContext, f: impl FnOnce(&View) -> R) -> R {
    window.read_with(cx, |view, _| f(view)).unwrap()
}

fn phase(window: WindowHandle<View>, cx: &VisualTestContext) -> Phase {
    read(window, cx, |v| v.table().game().turn_state().unwrap().phase)
}

/// Clicks the first spot offered.
fn click_first(window: WindowHandle<View>, cx: &mut VisualTestContext) {
    let position = read(window, cx, |v| {
        let s = v.snapshot().unwrap();
        let spot = s
            .clickable
            .corners
            .first()
            .map(|c| Spot::Corner(*c))
            .or_else(|| s.clickable.sides.first().map(|e| Spot::Side(*e)))
            .or_else(|| s.clickable.hexes.first().map(|t| Spot::Hex(*t)))
            .unwrap();
        v.spot_position(spot).unwrap()
    });
    cx.simulate_mouse_move(position, None, Modifiers::none());
    cx.simulate_click(position, Modifiers::none());
    cx.run_until_parked();
}

#[gpui::test]
fn the_board_is_painted_and_a_click_builds_where_it_lands(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook")],
        Duration::from_millis(300),
    );
    let bounds = read(window, &cx, View::board_bounds).expect("the board was painted");
    assert_eq!(bounds.size.width, px(1400.0 - isles_gui::view::PANEL_WIDTH));
    assert!(read(window, &cx, View::layout).is_some());
    assert!(read(window, &cx, |v| v.failure().is_none()));
    // A click at sea does nothing.
    cx.simulate_click(gpui::point(px(3.0), px(3.0)), Modifiers::none());
    assert_eq!(phase(window, &cx), Phase::SetupOutpost);
    click_first(window, &mut cx);
    assert_eq!(phase(window, &cx), Phase::SetupCauseway);
    click_first(window, &mut cx);
    // Now the bot is due: it moves only when its timer fires.
    assert_eq!(
        read(window, &cx, |v| v.table().bot_due().unwrap()),
        Some(PlayerId(1))
    );
    cx.executor().advance_clock(Duration::from_millis(100));
    assert_eq!(phase(window, &cx), Phase::SetupOutpost);
    cx.executor().advance_clock(Duration::from_millis(250));
    assert_eq!(
        phase(window, &cx),
        Phase::SetupCauseway,
        "the bot placed its outpost"
    );
    for _ in 0..4 {
        cx.executor().advance_clock(Duration::from_millis(300));
    }
    assert_eq!(
        read(window, &cx, |v| v.table().actor().unwrap()),
        Some(PlayerId(0)),
        "the bots finished their setup and it is the human's turn again"
    );
}

#[gpui::test]
fn keys_roll_and_choose_build_modes(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook")],
        Duration::from_millis(10),
    );
    for _ in 0..12 {
        if phase(window, &cx) == Phase::Roll {
            break;
        }
        if read(window, &cx, |v| v.table().actor().unwrap()).is_some() {
            click_first(window, &mut cx);
        } else {
            cx.executor().advance_clock(Duration::from_millis(20));
        }
    }
    assert_eq!(phase(window, &cx), Phase::Roll);
    cx.simulate_keystrokes("x");
    assert_eq!(phase(window, &cx), Phase::Roll, "unknown keys do nothing");
    cx.simulate_keystrokes("r");
    assert_ne!(phase(window, &cx), Phase::Roll, "r rolled the dice");
    if phase(window, &cx) == Phase::Main {
        let can = read(window, &cx, |v| {
            v.snapshot().unwrap().moves.can_build(BuildMode::Causeway)
        });
        cx.simulate_keystrokes("1");
        let mode = read(window, &cx, |v| v.snapshot().unwrap().picks.mode);
        assert_eq!(mode.is_some(), can);
        cx.simulate_keystrokes("escape");
        assert_eq!(
            read(window, &cx, |v| v.snapshot().unwrap().picks.mode),
            None
        );
        cx.simulate_keystrokes("e");
        assert_eq!(
            read(window, &cx, |v| v.table().actor().unwrap()),
            None,
            "e ended the turn"
        );
    }
}

#[gpui::test]
fn hotseat_players_take_the_keyboard_before_their_hand_is_shown(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("Ada"), Seat::human("Bo")],
        Duration::from_millis(10),
    );
    let screen = |cx: &mut VisualTestContext| read(window, cx, |v| v.snapshot().unwrap().screen);
    assert_eq!(screen(&mut cx), Screen::Handover(PlayerId(0)));
    assert!(read(window, &cx, |v| v.snapshot().unwrap().hand.is_none()));
    cx.simulate_keystrokes("space");
    assert_eq!(screen(&mut cx), Screen::Board);
    click_first(window, &mut cx);
    click_first(window, &mut cx);
    assert_eq!(screen(&mut cx), Screen::Handover(PlayerId(1)));
    cx.simulate_keystrokes("space");
    assert_eq!(screen(&mut cx), Screen::Board);
    assert_eq!(
        read(window, &cx, |v| v
            .snapshot()
            .unwrap()
            .hand
            .as_ref()
            .map(|h| h.player)),
        Some(PlayerId(1))
    );
}

/// The human's next command in a simple policy, or `None` when a bot is due.
fn next_command(view: &View) -> Option<Command> {
    let s = view.snapshot()?;
    if let Screen::Handover(_) = s.screen {
        return Some(Command::TakeKeyboard);
    }
    s.actor?;
    let m = &s.moves;
    if m.accept || m.decline {
        return Some(Command::Play(if m.accept {
            Action::AcceptTrade
        } else {
            Action::DeclineTrade
        }));
    }
    if let Some((_, victims)) = &s.picks.raid {
        return Some(Command::Raid(victims[0]));
    }
    if !m.discards.is_empty() {
        return Some(if m.discards.contains(&s.picks.discard) {
            Command::DiscardConfirm
        } else {
            Command::DiscardAuto
        });
    }
    if m.roll {
        return Some(Command::Play(Action::Roll));
    }
    if let Some(mode) = [BuildMode::Citadel, BuildMode::Outpost, BuildMode::Causeway]
        .into_iter()
        .find(|mode| m.can_build(*mode))
        && s.picks.mode != Some(mode)
    {
        return Some(Command::Build(mode));
    }
    if m.buy_charter {
        return Some(Command::Play(Action::BuyCharter));
    }
    if m.end_turn {
        return Some(Command::Play(Action::EndTurn));
    }
    s.other.first().map(|(_, a)| Command::Play(a.clone()))
}

#[gpui::test]
fn a_whole_game_ends_on_the_final_scores(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
        Duration::from_millis(1),
    );
    for _ in 0..20_000 {
        let screen = read(window, &cx, |v| v.snapshot().unwrap().screen);
        if let Screen::Over(_) = screen {
            break;
        }
        let has_spots = read(window, &cx, |v| {
            v.snapshot()
                .is_some_and(|s| s.actor.is_some() && !s.clickable.is_empty())
        });
        if has_spots {
            click_first(window, &mut cx);
            continue;
        }
        match read(window, &cx, next_command) {
            Some(command) => window
                .update(&mut cx, |view, _, cx| view.command(command, cx))
                .unwrap(),
            None => cx.executor().advance_clock(Duration::from_millis(2)),
        }
        cx.run_until_parked();
    }
    let screen = read(window, &cx, |v| v.snapshot().unwrap().screen);
    assert!(matches!(screen, Screen::Over(Some(_))), "{screen:?}");
    let seed = read(window, &cx, |v| v.snapshot().unwrap().seed);
    assert_eq!(seed, Some(21));
    // The bots stop, and the window keeps drawing the final scores.
    cx.executor().advance_clock(Duration::from_secs(5));
    assert!(read(window, &cx, |v| v.table().bot_due().unwrap()).is_none());
    window
        .update(&mut cx, |view, _, cx| view.step_bot(cx))
        .unwrap();
    assert!(read(window, &cx, |v| v.failure().is_none()));
}

/// Plays every human by [`next_command`] (and clicks) until `stop` holds.
fn drive(
    window: WindowHandle<View>,
    cx: &mut VisualTestContext,
    stop: impl Fn(&View) -> bool,
) -> bool {
    for _ in 0..20_000 {
        if read(window, cx, &stop) {
            return true;
        }
        let has_spots = read(window, cx, |v| {
            v.snapshot()
                .is_some_and(|s| s.actor.is_some() && !s.clickable.is_empty())
        });
        if has_spots {
            click_first(window, cx);
            continue;
        }
        match read(window, cx, next_command) {
            Some(command) => window
                .update(cx, |view, _, cx| view.command(command, cx))
                .unwrap(),
            None => cx.executor().advance_clock(Duration::from_millis(2)),
        }
        cx.run_until_parked();
    }
    false
}

/// The current human may offer a trade: their main phase, a card in hand,
/// and cards in every other hand.
fn may_offer(v: &View) -> bool {
    v.snapshot().is_some_and(|s| {
        s.phase == Phase::Main
            && s.actor == Some(s.current)
            && s.hand.as_ref().is_some_and(|h| h.cards.total() > 0)
            && s.seats.iter().all(|r| r.cards > 0)
    })
}

fn command(window: WindowHandle<View>, cx: &mut VisualTestContext, command: Command) {
    window
        .update(cx, |view, _, cx| view.command(command, cx))
        .unwrap();
    cx.run_until_parked();
}

/// Builds a one-for-one offer from the open picker: a card the proposer
/// holds for one they do not give and the table does not know the partner
/// to lack (the picker will not send an offer they surely cannot pay).
fn one_for_one(window: WindowHandle<View>, cx: &mut VisualTestContext) -> (Resource, Resource) {
    let (hand, known) = read(window, cx, |v| {
        let s = v.snapshot().unwrap();
        let trading = s.trading.clone().unwrap();
        let with = s.picks.offer.unwrap().with;
        (trading.hand, trading.partner(with).unwrap().known)
    });
    let (give, get) = Resource::ALL
        .into_iter()
        .filter(|r| hand[*r] > 0)
        .find_map(|give| {
            Resource::ALL
                .into_iter()
                .find(|r| *r != give && known.high[*r] > 0)
                .map(|get| (give, get))
        })
        .unwrap();
    command(window, cx, Command::OfferMore(Side::Give, give));
    command(window, cx, Command::OfferMore(Side::Get, get));
    (give, get)
}

#[gpui::test]
fn an_offer_is_built_in_the_panel_and_a_bot_answers_it(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook")],
        Duration::from_millis(50),
    );
    assert!(drive(window, &mut cx, may_offer));
    cx.simulate_keystrokes("t");
    let draft = read(window, &cx, |v| v.snapshot().unwrap().picks.offer);
    assert_eq!(draft.map(|d| d.with), Some(PlayerId(1)));
    let (give, get) = one_for_one(window, &mut cx);
    cx.simulate_keystrokes("enter");
    let s = read(window, &cx, |v| v.snapshot().cloned().unwrap());
    assert_eq!(s.phase, Phase::Offer);
    let offer = s.offer.unwrap();
    assert_eq!(
        (offer.give, offer.get),
        (Bundle::of(give, 1), Bundle::of(get, 1))
    );
    assert_eq!(s.toast.unwrap().news, TradeNews::Offered);
    // Rook answers on its timer.
    cx.executor().advance_clock(Duration::from_millis(60));
    let s = read(window, &cx, |v| v.snapshot().cloned().unwrap());
    assert_eq!(s.phase, Phase::Main);
    assert_ne!(s.toast.unwrap().news, TradeNews::Offered);
    assert!(read(window, &cx, |v| v.failure().is_none()));
}

#[gpui::test]
fn a_human_answers_another_humans_offer_after_the_hand_over(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("Ada"), Seat::human("Bo")],
        Duration::from_millis(10),
    );
    assert!(drive(window, &mut cx, may_offer));
    let me = read(window, &cx, |v| v.snapshot().unwrap().current);
    let other = PlayerId(1 - me.0);
    command(window, &mut cx, Command::ToggleOffer);
    one_for_one(window, &mut cx);
    cx.simulate_keystrokes("enter");
    let screen = |cx: &mut VisualTestContext| read(window, cx, |v| v.snapshot().unwrap().screen);
    assert_eq!(screen(&mut cx), Screen::Handover(other));
    // Regression: a second Enter (a double press) took the keyboard and
    // showed the responder's hand to the proposer.
    cx.simulate_keystrokes("enter");
    assert_eq!(screen(&mut cx), Screen::Handover(other));
    assert!(read(window, &cx, |v| v.snapshot().unwrap().hand.is_none()));
    cx.simulate_keystrokes("space");
    assert_eq!(screen(&mut cx), Screen::Board);
    let m = read(window, &cx, |v| v.snapshot().unwrap().moves.clone());
    assert!(m.decline);
    cx.simulate_keystrokes(if m.accept { "y" } else { "n" });
    assert_eq!(phase(window, &cx), Phase::Main);
    assert_eq!(
        screen(&mut cx),
        Screen::Handover(me),
        "back to the proposer"
    );
    let news = read(window, &cx, |v| {
        v.snapshot().unwrap().toast.clone().unwrap().news
    });
    assert_eq!(
        news,
        if m.accept {
            TradeNews::Accepted
        } else {
            TradeNews::Declined
        }
    );
    cx.simulate_keystrokes("space");
    assert_eq!(screen(&mut cx), Screen::Board);
    assert!(read(window, &cx, |v| v.failure().is_none()));
}

/// The human may offer a trade and the trade assistant has an idea.
fn has_ideas(v: &View) -> bool {
    may_offer(v)
        && v.snapshot()
            .and_then(|s| s.trading.as_ref())
            .is_some_and(|t| t.blocked().is_none() && !t.ideas.is_empty())
}

#[gpui::test]
fn a_trade_idea_is_clicked_in_the_picker_and_sent_to_a_bot(cx: &mut TestAppContext) {
    let (window, mut cx) = open(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
        Duration::from_millis(50),
    );
    assert!(drive(window, &mut cx, has_ideas));
    assert_eq!(
        read(window, &cx, |v| v.idea_position(0)),
        None,
        "picker closed"
    );
    cx.simulate_keystrokes("t");
    let ideas = read(window, &cx, |v| {
        v.snapshot().unwrap().trading.clone().unwrap().ideas
    });
    let draft =
        |cx: &VisualTestContext| read(window, cx, |v| v.snapshot().unwrap().picks.offer.unwrap());
    let terms = |d: isles_gui::trade::Draft| (d.with, d.give, d.get);
    let idea_terms = |i: usize| (ideas[i].with, ideas[i].give, ideas[i].get);
    assert_ne!(terms(draft(&cx)), idea_terms(0), "the picker opens empty");
    // Clicking the first idea fills the offer.
    let position = read(window, &cx, |v| v.idea_position(0)).expect("idea 0 is painted");
    cx.simulate_mouse_move(position, None, Modifiers::none());
    cx.simulate_click(position, Modifiers::none());
    cx.run_until_parked();
    assert_eq!(terms(draft(&cx)), idea_terms(0));
    // Tab moves to the next idea, and a digit picks one.
    cx.simulate_keystrokes("tab");
    assert_eq!(terms(draft(&cx)), idea_terms(1 % ideas.len()));
    cx.simulate_keystrokes("1");
    assert_eq!(terms(draft(&cx)), idea_terms(0));
    let preview = read(window, &cx, |v| v.snapshot().unwrap().offer_preview.clone());
    assert_ne!(preview, Vec::new());
    cx.simulate_keystrokes("enter");
    let s = read(window, &cx, |v| v.snapshot().cloned().unwrap());
    assert_eq!(s.phase, Phase::Offer);
    let offer = s.offer.unwrap();
    assert_eq!(
        (offer.responder, offer.give, offer.get),
        idea_terms(0),
        "the idea was sent"
    );
    // The bot answers on its timer.
    cx.executor().advance_clock(Duration::from_millis(60));
    let s = read(window, &cx, |v| v.snapshot().cloned().unwrap());
    assert_eq!(s.phase, Phase::Main);
    assert_ne!(s.toast.unwrap().news, TradeNews::Offered);
    assert!(read(window, &cx, |v| v.failure().is_none()));
}

#[gpui::test]
fn regression_send_and_the_offer_warnings_fit_in_the_smallest_window(cx: &mut TestAppContext) {
    // Five ideas once pushed the preview's warnings and Send below the edge
    // of a window at its minimum size (1100 x 720, see main.rs).
    let (window, mut cx) = open_sized(
        cx,
        vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
        Duration::from_millis(50),
        size(px(1100.0), px(720.0)),
    );
    // A turn with the most ideas the picker shows: the longest list.
    let full = |v: &View| {
        has_ideas(v)
            && v.snapshot()
                .and_then(|s| s.trading.as_ref())
                .is_some_and(|t| t.ideas.len() == isles_gui::assist::IDEAS_SHOWN)
    };
    assert!(drive(window, &mut cx, full));
    cx.simulate_keystrokes("t");
    let ideas = isles_gui::assist::IDEAS_SHOWN;
    cx.simulate_keystrokes(&ideas.to_string());
    let send = read(window, &cx, View::send_bounds).expect("Send is painted");
    assert!(
        send.bottom() <= px(720.0),
        "Send ends at {:?}, below the window",
        send.bottom()
    );
    // And the last idea's row is painted too.
    assert!(read(window, &cx, |v| v.idea_position(ideas - 1)).is_some());
}
