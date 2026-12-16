//! The trade assistant at a real table: ideas fill the offer picker (by
//! click or key), are sent to bots who answer them, drop an offer once it
//! is declined, and are worked out from public knowledge alone.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use isles::rel::{int, relation, row, text};
use isles::schema::{heading, knowledge_relation, names};
use isles::{Bundle, Config, Game, Knowledge, Offer, Phase, PlayerId, Resource, Seat, bot};
use isles_gui::assist::{Idea, Pay};
use isles_gui::table::{Command, Options, Table, TradeNews, shortcut};
use relvar::{Assignment, InMemoryEngine, StorageEngine};

const YOU: PlayerId = PlayerId(0);
const ROOK: PlayerId = PlayerId(1);
const WREN: PlayerId = PlayerId(2);

fn config(seed: u64) -> Config {
    Config {
        seed,
        seats: vec![Seat::human("You"), Seat::bot("Rook"), Seat::bot("Wren")],
    }
}

fn solo(seed: u64) -> Table<InMemoryEngine> {
    Table::new(
        Game::new_in_memory(&config(seed)).unwrap(),
        Options::default(),
    )
    .unwrap()
}

/// Whether the human may offer a trade now and the assistant has an idea.
fn has_ideas<E: StorageEngine>(t: &Table<E>) -> bool {
    let s = t.snapshot().unwrap();
    s.actor == Some(YOU)
        && s.trading
            .is_some_and(|tr| tr.blocked().is_none() && !tr.ideas.is_empty())
}

/// Plays the bots on their timer and the human with the bot's policy
/// (through the table's commands) until `stop` holds. `false` if the game
/// ends first.
fn play_until<E: StorageEngine>(t: &mut Table<E>, stop: impl Fn(&Table<E>) -> bool) -> bool {
    for _ in 0..6000 {
        if stop(t) {
            return true;
        }
        if t.step_bot().unwrap() {
            continue;
        }
        let Some(p) = t.actor().unwrap() else {
            return false;
        };
        let action = bot::choose(t.game(), p).unwrap();
        t.command(Command::Play(action)).unwrap();
    }
    false
}

#[test]
fn a_trade_idea_fills_the_picker_is_sent_and_a_declined_one_is_not_suggested_again() {
    let (mut declined, mut accepted) = (0, 0);
    'seeds: for seed in 0..40 {
        let mut t = solo(seed);
        for _ in 0..30 {
            if !play_until(&mut t, has_ideas) {
                continue 'seeds;
            }
            let s = t.snapshot().unwrap();
            // With the picker closed, digits still choose what to build.
            assert!(!matches!(shortcut("1", &s), Some(Command::OfferIdea(_))));
            assert_eq!(shortcut("tab", &s), None);
            t.command(Command::ToggleOffer).unwrap();
            let s = t.snapshot().unwrap();
            let trading = s.trading.clone().unwrap();
            assert_eq!(shortcut("1", &s), Some(Command::OfferIdea(0)));
            assert_eq!(shortcut("tab", &s), Some(Command::OfferIdea(0)));
            if trading.ideas.len() < 9 {
                assert_eq!(shortcut("9", &s), None, "no ninth idea");
            }
            t.command(shortcut("1", &s).unwrap()).unwrap();
            let s = t.snapshot().unwrap();
            let idea: Idea = trading.ideas[0].clone();
            let d = s.picks.offer.unwrap();
            assert_eq!((d.with, d.give, d.get), (idea.with, idea.give, idea.get));
            assert_eq!(
                shortcut("tab", &s),
                Some(Command::OfferIdea(1 % trading.ideas.len()))
            );
            assert_ne!(idea.pay, Pay::Cannot);
            let partner = trading.partner(idea.with).unwrap();
            assert!(partner.known.may_cover(&idea.get));
            assert!(
                s.offer_preview.iter().any(|n| n
                    .text
                    .starts_with(&format!("{} surely holds", partner.name))
                    || n.text.starts_with(&format!("{} may hold it", partner.name))),
                "{:?}",
                s.offer_preview
            );
            assert!(trading.offer(&d).is_ok());
            let before = t.game().hand(YOU).unwrap();
            t.command(shortcut("enter", &s).unwrap()).unwrap();
            assert_eq!(
                t.game().offer().unwrap(),
                Some(Offer {
                    proposer: YOU,
                    responder: idea.with,
                    give: idea.give,
                    get: idea.get,
                })
            );
            assert!(t.step_bot().unwrap(), "the bot answers");
            let s = t.snapshot().unwrap();
            match s.toast.unwrap().news {
                TradeNews::Declined => {
                    declined += 1;
                    let trading = s.trading.unwrap();
                    let partner = trading.partner(idea.with).unwrap();
                    assert!(partner.declined.contains(&(idea.give, idea.get)));
                    assert!(partner.asked >= 1);
                    assert!(
                        partner.turn_line().unwrap().contains("declined"),
                        "{:?}",
                        partner.turn_line()
                    );
                    assert!(
                        !trading
                            .ideas
                            .iter()
                            .any(|i| (i.with, i.give, i.get) == (idea.with, idea.give, idea.get)),
                        "a declined offer is not suggested again"
                    );
                }
                TradeNews::Accepted => {
                    accepted += 1;
                    let after = before
                        .checked_sub(&idea.give)
                        .and_then(|h| h.checked_add(&idea.get))
                        .unwrap();
                    assert_eq!(t.game().hand(YOU).unwrap(), after);
                }
                TradeNews::Offered => panic!("the offer was not answered"),
            }
            if declined > 0 && accepted > 0 {
                break 'seeds;
            }
        }
    }
    assert!(
        declined > 0 && accepted > 0,
        "declined {declined}, accepted {accepted}"
    );
}

#[test]
fn an_idea_is_only_taken_while_an_offer_may_be_made() {
    let mut t = solo(5);
    assert!(play_until(&mut t, has_ideas));
    t.command(Command::OfferIdea(99)).unwrap();
    assert_eq!(t.snapshot().unwrap().picks.offer, None, "no such idea");
    t.command(Command::OfferIdea(0)).unwrap();
    let s = t.snapshot().unwrap();
    assert!(s.picks.offer.is_some(), "an idea opens the picker");
    assert_ne!(s.offer_preview, Vec::new());
    t.command(Command::Cancel).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.picks.offer, None);
    assert_eq!(s.offer_preview, Vec::new());
}

// ---- ideas come from public knowledge only -----------------------------------

/// Every seat (the human's too) played by the bot until the human's main
/// phase; `None` if another seat's main phase comes first.
fn at_human_main(seed: u64) -> Option<Game<InMemoryEngine>> {
    let mut game = Game::new_in_memory(&config(seed)).unwrap();
    loop {
        let state = game.turn_state().unwrap();
        if state.phase == Phase::Main {
            return (state.current == YOU).then_some(game);
        }
        let p = game.awaiting().unwrap()[0];
        let a = bot::choose(&game, p).unwrap();
        game.apply(p, &a).unwrap();
    }
}

/// Gives each listed player their hand, and the table the listed knowledge
/// of it, moving the difference to or from the bank so cards are
/// conserved.
fn set_hands(
    game: Game<InMemoryEngine>,
    hands: &[(PlayerId, Bundle, Knowledge)],
) -> Game<InMemoryEngine> {
    let mut bank = game.bank().unwrap();
    let mut known = game.knowledge().unwrap();
    let mut held: BTreeMap<PlayerId, Bundle> = BTreeMap::new();
    for info in game.players().unwrap() {
        held.insert(info.id, game.hand(info.id).unwrap());
    }
    for &(p, hand, k) in hands {
        let old = held[&p];
        for r in Resource::ALL {
            bank[r] = bank[r] + old[r] - hand[r];
        }
        held.insert(p, hand);
        known.insert(p, k);
    }
    let hand_rows = held.iter().flat_map(|(p, h)| {
        Resource::ALL.map(|r| {
            row(&[
                int("player_id", p.0),
                text("resource", r.name()),
                int("amount", i64::from(h[r])),
            ])
            .unwrap()
        })
    });
    let bank_rows = Resource::ALL.map(|r| {
        row(&[
            text("resource", r.name()),
            int("amount", i64::from(bank[r])),
        ])
        .unwrap()
    });
    let mut db = game.into_database();
    db.multiple_assign(vec![
        (
            names::HAND,
            Assignment::Replace(relation(heading(names::HAND), hand_rows).unwrap()),
        ),
        (
            names::BANK,
            Assignment::Replace(relation(heading(names::BANK), bank_rows).unwrap()),
        ),
        (
            names::KNOWN,
            Assignment::Replace(knowledge_relation(&known).unwrap()),
        ),
    ])
    .unwrap();
    Game::from_database(db).unwrap()
}

/// A citadel lacks one grain and a charter one salt; two clay are spare.
fn mine() -> Bundle {
    Bundle::from_pairs(&[
        (Resource::Clay, 2),
        (Resource::Grain, 1),
        (Resource::Copper, 3),
    ])
}

/// The ideas at seed `seed`'s first main phase of the human, with the hands
/// and knowledge `rook` and `wren` set.
fn ideas_with(
    seed: u64,
    rook: (Bundle, Knowledge),
    wren: (Bundle, Knowledge),
) -> Option<Vec<Idea>> {
    let game = at_human_main(seed)?;
    let game = set_hands(
        game,
        &[
            (YOU, mine(), Knowledge::exact(mine())),
            (ROOK, rook.0, rook.1),
            (WREN, wren.0, wren.1),
        ],
    );
    let t = Table::new(game, Options::default()).unwrap();
    let trading = t.snapshot().unwrap().trading.unwrap();
    for p in &trading.partners {
        assert_eq!(p.known, t.game().known(p.player).unwrap());
        assert_eq!(p.cards, t.game().hand(p.player).unwrap().total());
    }
    Some(trading.ideas)
}

#[test]
fn trade_ideas_never_read_another_players_hand() {
    // Rook and Wren hold three cards each, which the table never saw: the
    // ideas are the same whichever of them holds the grain, so the
    // assistant cannot have looked (an idea is public once sent).
    let grain = Bundle::of(Resource::Grain, 3);
    let timber = Bundle::of(Resource::Timber, 3);
    let unseen = Knowledge::vague(3);
    let mut compared = 0;
    for seed in 0..20 {
        let Some(one_way) = ideas_with(seed, (grain, unseen), (timber, unseen)) else {
            continue;
        };
        let other_way = ideas_with(seed, (timber, unseen), (grain, unseen)).unwrap();
        assert_eq!(one_way, other_way, "seed {seed}");
        compared += usize::from(!one_way.is_empty());
    }
    assert!(compared > 0, "no seed had an idea to compare");
}

#[test]
fn trade_ideas_ask_whom_the_table_knows_holds_the_card_and_never_who_lacks_it() {
    // The table saw Rook's three grain; Wren's three cards are unseen.
    let grain = Bundle::of(Resource::Grain, 3);
    let mut surely = 0;
    for seed in 0..20 {
        let Some(ideas) = ideas_with(
            seed,
            (grain, Knowledge::exact(grain)),
            (Bundle::of(Resource::Salt, 3), Knowledge::vague(3)),
        ) else {
            continue;
        };
        for idea in &ideas {
            if idea.with == ROOK {
                assert!(grain.covers(&idea.get), "seed {seed}: {idea:?}");
                assert_eq!(idea.pay, Pay::Surely);
                surely += 1;
            } else {
                assert_eq!(idea.pay, Pay::Maybe, "seed {seed}: {idea:?}");
            }
        }
    }
    assert!(surely > 0, "no idea asked Rook for the grain the table saw");
}

#[test]
fn an_offer_the_table_knows_cannot_be_paid_is_not_sent_but_explained() {
    // Rook surely holds only salt: asking Rook for grain is refused before
    // it reaches the engine, and the preview says why.
    let salt = Bundle::of(Resource::Salt, 3);
    let game = (0..20).find_map(at_human_main).unwrap();
    let game = set_hands(
        game,
        &[
            (YOU, mine(), Knowledge::exact(mine())),
            (ROOK, salt, Knowledge::exact(salt)),
            (WREN, Bundle::of(Resource::Timber, 3), Knowledge::vague(3)),
        ],
    );
    let mut t = Table::new(game, Options::default()).unwrap();
    t.command(Command::ToggleOffer).unwrap();
    t.command(Command::OfferTo(ROOK)).unwrap();
    t.command(Command::OfferMore(
        isles_gui::trade::Side::Give,
        Resource::Clay,
    ))
    .unwrap();
    t.command(Command::OfferMore(
        isles_gui::trade::Side::Get,
        Resource::Grain,
    ))
    .unwrap();
    let why = "Rook cannot pay 1 grain: the table knows they hold no grain.";
    let s = t.snapshot().unwrap();
    assert!(
        s.offer_preview.iter().any(|n| n.text == why),
        "{:?}",
        s.offer_preview
    );
    t.command(Command::OfferSend).unwrap();
    let s = t.snapshot().unwrap();
    assert_eq!(s.status.as_deref(), Some(why));
    assert_eq!(s.phase, Phase::Main, "nothing was sent");
    assert!(s.picks.offer.is_some(), "the draft is kept");
    // Asked of Wren (who may hold anything), it goes.
    t.command(Command::OfferTo(WREN)).unwrap();
    t.command(Command::OfferSend).unwrap();
    assert_eq!(t.game().turn_state().unwrap().phase, Phase::Offer);
    assert!(matches!(
        t.game().offer().unwrap(),
        Some(Offer {
            responder: WREN,
            ..
        })
    ));
}

#[test]
fn regression_a_declined_offer_is_not_suggested_again_after_resuming_mid_turn() {
    // The declines were once kept in the table's memory only: a game saved
    // and loaded mid-turn suggested the same refused offer again, and
    // sending it wasted one of the turn's offers.
    let mut checked = 0;
    'seeds: for seed in 0..40 {
        let dir = tempfile::tempdir().unwrap();
        let save = dir.path().join("game");
        let mut t = Table::new(
            isles_cli::app::create_saved(&save, &config(seed)).unwrap(),
            Options::default(),
        )
        .unwrap();
        for _ in 0..30 {
            if !play_until(&mut t, has_ideas) {
                continue 'seeds;
            }
            t.command(Command::ToggleOffer).unwrap();
            let idea = t.snapshot().unwrap().trading.unwrap().ideas[0].clone();
            t.command(Command::OfferIdea(0)).unwrap();
            t.command(Command::OfferSend).unwrap();
            assert!(t.step_bot().unwrap(), "the bot answers");
            if t.game().offers_declined().unwrap().is_empty() {
                continue;
            }
            let terms = (idea.give, idea.get);
            let blocked = |t: &Table<relvar::PersistentEngine>| {
                let trading = t.snapshot().unwrap().trading.unwrap();
                let partner = trading.partner(idea.with).unwrap().clone();
                assert!(partner.declined.contains(&terms), "{partner:?}");
                assert!(
                    !trading
                        .ideas
                        .iter()
                        .any(|i| i.with == idea.with && (i.give, i.get) == terms),
                    "{:?}",
                    trading.ideas
                );
            };
            blocked(&t);
            drop(t);
            let t = Table::new(
                isles_cli::app::load_saved(&save).unwrap(),
                Options::default(),
            )
            .unwrap();
            blocked(&t);
            checked += 1;
            continue 'seeds;
        }
    }
    assert!(checked >= 3, "only {checked} games declined an idea");
}
