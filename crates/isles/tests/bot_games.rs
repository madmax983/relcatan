//! Whole games played by the heuristic bot: they finish, every move the bot
//! picks is a listed legal move (or a trade offer, which is never listed),
//! the same seed replays the same game, the bot beats a random player, bots
//! propose trades to each other and complete some, and its trade answers
//! make sense.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use isles::rel::{int, relation, row, text};
use isles::rng::Rng;
use std::collections::BTreeMap;

use isles::schema::{heading, knowledge_relation, names};
use isles::{
    Action, Bundle, Config, Event, Game, Knowledge, Phase, PlayerId, Resource, Seat, bot, cost,
};
use relvar::{Assignment, InMemoryEngine};

/// Most moves a game may take before the test calls it stuck.
const MAX_MOVES: usize = 3000;
/// Most turns a game may take before the test calls it stuck.
const MAX_TURNS: u32 = 400;

/// Who plays a seat in these tests.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Player {
    Bot,
    Random,
}

struct Outcome {
    game: Game<InMemoryEngine>,
    winner: Option<PlayerId>,
    turns: u32,
    moves: usize,
    /// Offers made, accepted and declined.
    offers: (usize, usize, usize),
    /// Summed over every move (with `check`): cards in all hands, and how
    /// many of them the table surely knew (the lows).
    known_cards: (u64, u64),
}

fn new_game(seed: u64, seats: usize) -> Game<InMemoryEngine> {
    let config = Config {
        seed,
        seats: (0..seats).map(|i| Seat::bot(format!("bot {i}"))).collect(),
    };
    Game::new_in_memory(&config).unwrap()
}

/// A random legal move, preferring anything over ending the turn (as the
/// random-play test does) so the random player does build.
fn random_move(game: &Game<InMemoryEngine>, p: PlayerId, rng: &mut Rng) -> Action {
    let actions = game.legal_actions(p).unwrap();
    let non_end: Vec<&Action> = actions.iter().filter(|a| **a != Action::EndTurn).collect();
    if !non_end.is_empty() && rng.below(4) > 0 {
        non_end[rng.below(non_end.len() as u64) as usize].clone()
    } else {
        actions[rng.below(actions.len() as u64) as usize].clone()
    }
}

/// Plays a game to the end (or the move cap). With `check`, every bot move
/// is checked against the legal list first.
fn play(seed: u64, players: &[Player], check: bool) -> Outcome {
    let mut game = new_game(seed, players.len());
    let mut rng = Rng::new(seed ^ 0xD1CE);
    let mut moves = 0;
    let mut offers = (0, 0, 0);
    let mut known_cards = (0, 0);
    while moves < MAX_MOVES {
        let awaiting = game.awaiting().unwrap();
        let Some(&p) = awaiting.first() else { break };
        if game.turn_state().unwrap().turn > MAX_TURNS {
            break;
        }
        let action = match players[p.0 as usize] {
            Player::Bot => {
                let a = bot::choose(&game, p)
                    .unwrap_or_else(|e| panic!("seed {seed}: bot {p} could not choose: {e}"));
                // Offers are never listed (their variety is unbounded); they
                // must still apply, which the apply below checks.
                if check && !matches!(a, Action::OfferTrade { .. }) {
                    let legal = game.legal_actions(p).unwrap();
                    assert!(
                        legal.contains(&a),
                        "seed {seed}: bot {p} chose {a:?}, not among {legal:?}"
                    );
                }
                a
            }
            Player::Random => random_move(&game, p, &mut rng),
        };
        let events = game
            .apply(p, &action)
            .unwrap_or_else(|e| panic!("seed {seed}: move {action:?} by {p} failed: {e}"));
        for e in &events {
            match e {
                Event::Offered { .. } => offers.0 += 1,
                Event::OfferAccepted { .. } => offers.1 += 1,
                Event::OfferDeclined { .. } => offers.2 += 1,
                _ => {}
            }
        }
        if check {
            // The table's knowledge contains every hand after every move.
            for (q, k) in game.knowledge().unwrap() {
                let hand = game.hand(q).unwrap();
                assert!(
                    k.contains(&hand),
                    "seed {seed}: after {action:?}, {q}'s {hand} is outside {k:?}"
                );
                known_cards.0 += u64::from(hand.total());
                known_cards.1 += u64::from(k.low.total());
            }
        }
        moves += 1;
    }
    let winner = game.winner().unwrap();
    let turns = game.turn_state().unwrap().turn;
    Outcome {
        game,
        winner,
        turns,
        moves,
        offers,
        known_cards,
    }
}

fn bots(seats: usize) -> Vec<Player> {
    vec![Player::Bot; seats]
}

/// Asserts a bot-only game ends with a winner on the winner's own turn.
fn assert_finishes(seed: u64, seats: usize, check: bool) -> u32 {
    let out = play(seed, &bots(seats), check);
    let state = out.game.turn_state().unwrap();
    assert_eq!(
        state.phase,
        Phase::Over,
        "seed {seed}, {seats} seats: no winner after {} moves, turn {}",
        out.moves,
        out.turns
    );
    let winner = out.winner.unwrap();
    assert_eq!(winner, state.current, "seed {seed}: won off-turn");
    let points = out
        .game
        .scores()
        .unwrap()
        .into_iter()
        .find(|s| s.player == winner)
        .unwrap()
        .total_points();
    assert!(points >= 10, "seed {seed}: winner has only {points} points");
    out.turns
}

#[test]
fn bot_games_finish_with_a_winner_for_every_table_size() {
    for seats in 2..=4 {
        for seed in 0..3 {
            assert_finishes(100 + seed, seats, true);
        }
    }
}

#[test]
fn every_bot_move_is_a_listed_legal_move() {
    assert_finishes(7, 3, true);
}

#[test]
fn the_same_seed_replays_the_same_game() {
    let a = play(42, &bots(3), false);
    let b = play(42, &bots(3), false);
    assert_eq!(a.moves, b.moves);
    assert_eq!(a.game.log(100_000).unwrap(), b.game.log(100_000).unwrap());
    assert_eq!(a.game.turn_state().unwrap(), b.game.turn_state().unwrap());
}

#[test]
fn bots_propose_trades_to_each_other_and_complete_them() {
    let (mut made, mut accepted, mut declined) = (0, 0, 0);
    for seed in 0..6 {
        let out = play(300 + seed, &bots(2 + seed as usize % 3), true);
        assert_eq!(
            out.game.turn_state().unwrap().phase,
            Phase::Over,
            "seed {seed}"
        );
        let (m, a, d) = out.offers;
        assert_eq!(m, a + d, "seed {seed}: every offer is answered");
        made += m;
        accepted += a;
        declined += d;
    }
    println!("{made} offers: {accepted} accepted, {declined} declined");
    assert!(accepted > 0, "no bot ever accepted a bot's offer");
}

#[test]
fn bot_games_keep_the_tables_knowledge_sound_and_sharp() {
    // Sound after every move (checked in `play`), and far from the trivial
    // bounds: the table surely knows a good share of the cards in hand.
    let (mut cards, mut surely) = (0, 0);
    for seats in 2..=4 {
        let out = play(500 + seats as u64, &bots(seats), true);
        cards += out.known_cards.0;
        surely += out.known_cards.1;
    }
    println!("the table surely knew {surely} of {cards} cards in hand, over every move");
    assert!(surely > 0, "no low bound above zero in any bot game");
    assert!(
        surely * 2 > cards,
        "the table surely knew only {surely} of {cards} cards"
    );
}

#[test]
#[ignore = "diagnostic; run with --release -- --ignored --nocapture"]
fn bot_trade_report() {
    for seats in 2..=4 {
        let (mut made, mut accepted, mut turns) = (0, 0, 0);
        for seed in 0..20u64 {
            let out = play(3_000 + seed, &bots(seats), false);
            made += out.offers.0;
            accepted += out.offers.1;
            turns += out.turns;
        }
        println!("{seats} seats, 20 games: {made} offers, {accepted} accepted, {turns} turns");
    }
}

#[test]
fn choose_on_a_finished_game_is_an_error() {
    let out = play(100, &bots(2), false);
    let winner = out.winner.unwrap();
    assert!(bot::choose(&out.game, winner).is_err());
}

#[test]
fn the_bot_beats_a_random_player() {
    let mut wins = 0;
    for seed in 0..10 {
        // Alternate who goes first.
        let players = if seed % 2 == 0 {
            [Player::Bot, Player::Random]
        } else {
            [Player::Random, Player::Bot]
        };
        let out = play(500 + seed, &players, false);
        if let Some(w) = out.winner
            && players[w.0 as usize] == Player::Bot
        {
            wins += 1;
        }
    }
    assert!(wins >= 7, "the bot won only {wins} of 10 games");
}

#[test]
#[ignore = "long sweep; run with --release -- --ignored"]
fn bot_sweep_many_seeds() {
    for seats in 2..=4 {
        let mut total = 0;
        let seeds = 0..30u64;
        let n = seeds.clone().count() as u32;
        for seed in seeds {
            total += assert_finishes(1_000 + seed, seats, true);
        }
        println!(
            "{seats} seats: average {} turns to win",
            f64::from(total) / f64::from(n)
        );
    }
    let mut wins = 0;
    for seed in 0..40 {
        let players = if seed % 2 == 0 {
            [Player::Bot, Player::Random]
        } else {
            [Player::Random, Player::Bot]
        };
        let out = play(2_000 + seed, &players, false);
        if out
            .winner
            .is_some_and(|w| players[w.0 as usize] == Player::Bot)
        {
            wins += 1;
        }
    }
    println!("bot beat random in {wins} of 40");
    assert!(wins >= 32);
}

// ---- trade answers -----------------------------------------------------------

/// Plays bot moves until the game reaches the main phase of a turn.
fn to_main_phase(seed: u64, seats: usize) -> Game<InMemoryEngine> {
    let mut game = new_game(seed, seats);
    loop {
        let state = game.turn_state().unwrap();
        if state.phase == Phase::Main {
            return game;
        }
        let p = game.awaiting().unwrap()[0];
        let a = bot::choose(&game, p).unwrap();
        game.apply(p, &a).unwrap();
    }
}

/// Gives `p` exactly `hand`, moving the difference to or from the bank so
/// that cards are still conserved. The table is told only the new hand's
/// size: what it knows of `p`'s hand becomes [`Knowledge::vague`] for that
/// many cards, so two hands of the same size set this way are equally
/// known.
fn set_hand(game: Game<InMemoryEngine>, p: PlayerId, hand: Bundle) -> Game<InMemoryEngine> {
    let mut known = game.knowledge().unwrap();
    known.insert(p, Knowledge::vague(hand.total()));
    set_hand_known(game, p, hand, &known)
}

/// Sets `p`'s hand as [`set_hand`] does, and the table's knowledge of every
/// hand to `known`.
fn set_hand_known(
    game: Game<InMemoryEngine>,
    p: PlayerId,
    hand: Bundle,
    known: &BTreeMap<PlayerId, Knowledge>,
) -> Game<InMemoryEngine> {
    let old = game.hand(p).unwrap();
    let mut bank = game.bank().unwrap();
    for r in Resource::ALL {
        bank[r] = bank[r] + old[r] - hand[r];
    }
    let players = game.players().unwrap();
    let mut hands = Vec::new();
    for info in &players {
        let h = if info.id == p {
            hand
        } else {
            game.hand(info.id).unwrap()
        };
        for r in Resource::ALL {
            hands.push(
                row(&[
                    int("player_id", info.id.0),
                    text("resource", r.name()),
                    int("amount", i64::from(h[r])),
                ])
                .unwrap(),
            );
        }
    }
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
            Assignment::Replace(relation(heading(names::HAND), hands).unwrap()),
        ),
        (
            names::BANK,
            Assignment::Replace(relation(heading(names::BANK), bank_rows).unwrap()),
        ),
        (
            names::KNOWN,
            Assignment::Replace(knowledge_relation(known).unwrap()),
        ),
    ])
    .unwrap();
    Game::from_database(db).unwrap()
}

#[test]
fn refuses_a_trade_it_cannot_pay_for() {
    let game = to_main_phase(3, 2);
    let game = set_hand(
        game,
        PlayerId(1),
        Bundle::from_pairs(&[(Resource::Timber, 1)]),
    );
    let generous = Bundle([2; 5]);
    let pay = Bundle::of(Resource::Copper, 1);
    assert!(!bot::accepts_trade(&game, PlayerId(1), PlayerId(0), &generous, &pay).unwrap());
}

#[test]
fn accepts_a_clearly_good_deal() {
    let game = to_main_phase(3, 2);
    // Three timber it has no use for, swapped for exactly what an outpost lacks.
    let game = set_hand(
        game,
        PlayerId(1),
        Bundle::from_pairs(&[
            (Resource::Timber, 4),
            (Resource::Clay, 1),
            (Resource::Grain, 1),
        ]),
    );
    let receive = Bundle::from_pairs(&[(Resource::Salt, 1), (Resource::Copper, 1)]);
    let pay = Bundle::of(Resource::Timber, 2);
    assert!(bot::accepts_trade(&game, PlayerId(1), PlayerId(0), &receive, &pay).unwrap());
}

#[test]
fn refuses_a_trade_that_sets_it_back() {
    let game = to_main_phase(3, 2);
    let game = set_hand(
        game,
        PlayerId(1),
        Bundle::from_pairs(&[(Resource::Grain, 2), (Resource::Copper, 3)]),
    );
    // Giving up a copper of a paid-for citadel for one timber.
    let receive = Bundle::of(Resource::Timber, 1);
    let pay = Bundle::of(Resource::Copper, 1);
    assert!(!bot::accepts_trade(&game, PlayerId(1), PlayerId(0), &receive, &pay).unwrap());
    // And an empty trade is not worth taking either.
    assert!(
        !bot::accepts_trade(
            &game,
            PlayerId(1),
            PlayerId(0),
            &Bundle::EMPTY,
            &Bundle::EMPTY
        )
        .unwrap()
    );
}

#[test]
fn refuses_to_trade_with_itself() {
    let game = to_main_phase(3, 2);
    let gift = Bundle::of(Resource::Grain, 1);
    assert!(!bot::accepts_trade(&game, PlayerId(1), PlayerId(1), &gift, &Bundle::EMPTY).unwrap());
}

#[test]
fn refuses_a_proposer_close_to_winning() {
    // Play bot moves until someone shows 8 public points with the game still on.
    let mut game = new_game(11, 2);
    let leader = loop {
        assert_ne!(
            game.turn_state().unwrap().phase,
            Phase::Over,
            "nobody reached 8"
        );
        if let Some(s) = game
            .scores()
            .unwrap()
            .into_iter()
            .find(|s| s.public_points() >= 8)
        {
            break s.player;
        }
        let p = game.awaiting().unwrap()[0];
        let a = bot::choose(&game, p).unwrap();
        game.apply(p, &a).unwrap();
    };
    let other = PlayerId(1 - leader.0);
    let game = set_hand(game, other, Bundle::of(Resource::Timber, 1));
    // A gift of five cards for one timber: still no.
    let receive = Bundle([1; 5]);
    let pay = Bundle::of(Resource::Timber, 1);
    assert!(!bot::accepts_trade(&game, other, leader, &receive, &pay).unwrap());
    // The same deal from the trailing player is accepted.
    assert!(bot::accepts_trade(&game, leader, other, &receive, &Bundle::EMPTY).unwrap());
}

#[test]
fn a_bot_answers_an_offer_as_accepts_trade_says() {
    let (p0, p1) = (PlayerId(0), PlayerId(1));
    let game = to_main_phase(3, 2);
    let current = game.turn_state().unwrap().current;
    assert_eq!(current, p0, "seed 3 reaches player 0's main phase first");
    let game = set_hand(
        game,
        p1,
        Bundle::from_pairs(&[
            (Resource::Timber, 4),
            (Resource::Clay, 1),
            (Resource::Grain, 1),
        ]),
    );
    let mut game = set_hand(
        game,
        p0,
        Bundle::from_pairs(&[(Resource::Salt, 1), (Resource::Copper, 1)]),
    );
    // Player 0 gives what player 1's outpost lacks, for two spare timber.
    let give = Bundle::from_pairs(&[(Resource::Salt, 1), (Resource::Copper, 1)]);
    let get = Bundle::of(Resource::Timber, 2);
    assert!(bot::accepts_trade(&game, p1, p0, &give, &get).unwrap());
    game.apply(
        p0,
        &Action::OfferTrade {
            with: p1,
            give,
            get,
        },
    )
    .unwrap();
    assert_eq!(bot::choose(&game, p1).unwrap(), Action::AcceptTrade);
    // The proposer has no move while the offer is pending.
    assert!(bot::choose(&game, p0).is_err());
    game.apply(p1, &Action::AcceptTrade).unwrap();
    // The reverse deal sets player 1 back: declined. And an offer it
    // cannot pay is declined too.
    for (give, get) in [
        (Bundle::of(Resource::Timber, 2), give),
        (
            Bundle::of(Resource::Timber, 1),
            Bundle::of(Resource::Grain, 5),
        ),
    ] {
        game.apply(
            p0,
            &Action::OfferTrade {
                with: p1,
                give,
                get,
            },
        )
        .unwrap();
        assert_eq!(bot::choose(&game, p1).unwrap(), Action::DeclineTrade);
        game.apply(p1, &Action::DeclineTrade).unwrap();
    }
    assert_eq!(
        game.offers_made().unwrap().len(),
        cost::OFFERS_PER_TURN as usize
    );
}

/// Regression: a bot chose its trade partner by reading the partners'
/// hands, so its public offer told the table what a human held. The choice
/// must depend only on what everyone can see: swapping two opponents' hands
/// of the same size changes nothing.
///
/// What the table knows of a hand is public and the bot may use it, so the
/// two hands must be equally known for the swap to be a fair test:
/// [`set_hand`] tells the table only each new hand's size, so both
/// opponents' knowledge is `Knowledge::vague(3)` either way.
#[test]
fn a_bot_chooses_its_trade_partner_without_reading_their_hand() {
    let (p0, p1, p2) = (PlayerId(0), PlayerId(1), PlayerId(2));
    // A citadel lacks one grain; two clay are spare. No timber, so no
    // causeway, and no salt, so no charter, comes first.
    let mine = Bundle::from_pairs(&[
        (Resource::Clay, 2),
        (Resource::Grain, 1),
        (Resource::Copper, 3),
    ]);
    let grain = Bundle::of(Resource::Grain, 3);
    let timber = Bundle::of(Resource::Timber, 3);
    let mut offers = 0;
    for seed in 0..12 {
        if to_main_phase(seed, 3).turn_state().unwrap().current != p0 {
            continue;
        }
        let choose = |a: Bundle, b: Bundle| {
            let g = set_hand(set_hand(to_main_phase(seed, 3), p0, mine), p1, a);
            bot::choose(&set_hand(g, p2, b), p0).unwrap()
        };
        let one_way = choose(grain, timber);
        assert_eq!(one_way, choose(timber, grain), "seed {seed}");
        let g = set_hand(set_hand(to_main_phase(seed, 3), p0, mine), p1, grain);
        let g = set_hand(g, p2, timber);
        assert_eq!(g.known(p1).unwrap(), g.known(p2).unwrap());
        if matches!(one_way, Action::OfferTrade { .. }) {
            offers += 1;
        }
    }
    assert!(offers > 0, "no seed made the bot offer a trade");
}

/// A citadel lacks one grain and two clay are spare (as in the test above),
/// with partners' hands and what the table knows of them set for each seed
/// where player 0 reaches the main phase first: the bot's offer, if any.
fn offer_with_known(seed: u64, p1: (Bundle, Knowledge), p2: (Bundle, Knowledge)) -> Option<Action> {
    let (p0, one, two) = (PlayerId(0), PlayerId(1), PlayerId(2));
    let mine = Bundle::from_pairs(&[
        (Resource::Clay, 2),
        (Resource::Grain, 1),
        (Resource::Copper, 3),
    ]);
    let game = to_main_phase(seed, 3);
    if game.turn_state().unwrap().current != p0 {
        return None;
    }
    let mut game = set_hand(game, p0, mine);
    for (p, (hand, k)) in [(one, p1), (two, p2)] {
        let mut known = game.knowledge().unwrap();
        known.insert(p, k);
        game = set_hand_known(game, p, hand, &known);
    }
    Some(bot::choose(&game, p0).unwrap())
}

/// A partner's hand and what the table knows of it.
type Partner = (Bundle, Knowledge);

/// Both ways round: `(seen, unseen)` for players 1 and 2, then swapped.
/// Yields the seat given `seen` and the two `(hand, knowledge)` pairs.
const fn both_ways(seen: Partner, unseen: Partner) -> [(PlayerId, Partner, Partner); 2] {
    [(PlayerId(1), seen, unseen), (PlayerId(2), unseen, seen)]
}

#[test]
fn a_bot_asks_a_partner_the_table_knows_holds_the_card() {
    // Both opponents hold a timber and two grain; the table saw one's hand,
    // while the other's could be anything. A card the seen hand surely
    // holds is asked of that player whenever they would accept, which the
    // bot can tell from the known hand. (A bot blind to the table's
    // knowledge asks the same seat both ways round.)
    let hand = Bundle::from_pairs(&[(Resource::Timber, 1), (Resource::Grain, 2)]);
    let mut asked_seen = 0;
    for seed in 0..12 {
        for (seen, p1, p2) in both_ways((hand, Knowledge::exact(hand)), (hand, Knowledge::vague(3)))
        {
            let Some(Action::OfferTrade { with, give, get }) = offer_with_known(seed, p1, p2)
            else {
                continue;
            };
            if with == seen {
                asked_seen += 1;
            } else if hand.covers(&get) {
                let game = set_hand(to_main_phase(seed, 3), seen, hand);
                assert!(
                    !bot::accepts_trade(&game, seen, PlayerId(0), &give, &get).unwrap(),
                    "seed {seed}: asked {with} for {get} though {seen} surely holds it"
                );
            }
        }
    }
    assert!(
        asked_seen > 0,
        "no seed asked the partner whose hand was seen"
    );
}

#[test]
fn a_bot_never_asks_a_partner_who_surely_lacks_the_card() {
    // One opponent surely holds only salt (the table saw three); the
    // other's three cards are unknown. Nobody is asked for a card the
    // table knows they lack.
    let salt = Bundle::of(Resource::Salt, 3);
    let seen = (salt, Knowledge::exact(salt));
    let unseen = (Bundle::of(Resource::Grain, 3), Knowledge::vague(3));
    let mut offers = 0;
    for seed in 0..12 {
        for (lacking, p1, p2) in both_ways(seen, unseen) {
            if let Some(Action::OfferTrade { with, get, .. }) = offer_with_known(seed, p1, p2) {
                offers += 1;
                let known = if with == lacking { seen.1 } else { unseen.1 };
                assert!(
                    known.may_cover(&get),
                    "seed {seed}: asked {with} for {get}, which the table knows they lack"
                );
            }
        }
    }
    assert!(offers > 0, "no seed made the bot offer a trade");
}

// ---- the bot's counsel for a human proposer -----------------------------------

/// Offers of one or two cards for one, every resource pair.
fn small_offers() -> Vec<(Bundle, Bundle)> {
    let mut out = Vec::new();
    for give in Resource::ALL {
        for get in Resource::ALL {
            if give != get {
                out.push((Bundle::of(give, 1), Bundle::of(get, 1)));
                out.push((Bundle::of(give, 2), Bundle::of(get, 1)));
            }
        }
    }
    out
}

#[test]
fn trade_counsel_answers_as_the_bot_does_when_the_hand_is_known() {
    // When the table knows a partner's hand card for card, the counsel's
    // verdict is the bot's real answer to every offer it can pay.
    let (me, partner) = (PlayerId(0), PlayerId(1));
    let hand = Bundle::from_pairs(&[(Resource::Grain, 2), (Resource::Clay, 1)]);
    let mut welcomed = 0;
    for seed in 0..6 {
        let game = to_main_phase(seed, 3);
        let mut known = game.knowledge().unwrap();
        known.insert(partner, Knowledge::exact(hand));
        let game = set_hand_known(game, partner, hand, &known);
        let counsel = bot::TradeCounsel::read(&game, me).unwrap();
        for (give, get) in small_offers() {
            if !hand.covers(&get) {
                continue;
            }
            let real = bot::accepts_trade(&game, partner, me, &give, &get).unwrap();
            assert_eq!(
                counsel.may_welcome(partner, &give, &get),
                real,
                "seed {seed}: {give} for {get}"
            );
            welcomed += usize::from(real);
        }
        assert!(!counsel.may_welcome(me, &Bundle::of(Resource::Salt, 1), &hand));
        assert!(!counsel.may_welcome(PlayerId(9), &Bundle::of(Resource::Salt, 1), &hand));
    }
    assert!(welcomed > 0, "no offer was ever welcome");
}

#[test]
fn trade_counsel_never_reads_the_partners_hand() {
    // Two opponents equally known to the table (three unseen cards each)
    // with different hands, both ways round: the counsel's verdicts are
    // the same, so it cannot have read either hand.
    let (me, p1, p2) = (PlayerId(0), PlayerId(1), PlayerId(2));
    let grain = Bundle::of(Resource::Grain, 3);
    let timber = Bundle::of(Resource::Timber, 3);
    for seed in 0..6 {
        let verdicts = |a: Bundle, b: Bundle| {
            let game = set_hand(set_hand(to_main_phase(seed, 3), p1, a), p2, b);
            let counsel = bot::TradeCounsel::read(&game, me).unwrap();
            small_offers()
                .iter()
                .map(|(give, get)| {
                    (
                        counsel.may_welcome(p1, give, get),
                        counsel.may_welcome(p2, give, get),
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            verdicts(grain, timber),
            verdicts(timber, grain),
            "seed {seed}"
        );
    }
}

#[test]
fn trade_counsel_yields_are_what_the_dice_produce() {
    // Pips per 36 rolls: every roll but 7, weighted by its chances, of
    // what the production query collects for it.
    for seed in [1, 4, 9] {
        let game = to_main_phase(seed, 4);
        let counsel = bot::TradeCounsel::read(&game, PlayerId(0)).unwrap();
        let mut expected: BTreeMap<PlayerId, [u32; 5]> = BTreeMap::new();
        for roll in (2..=12).filter(|r| *r != 7) {
            for (p, b) in game.production(roll).unwrap() {
                let e = expected.entry(p).or_default();
                for r in Resource::ALL {
                    e[r.index()] += isles::board::pips(roll) * b[r];
                }
            }
        }
        for p in (0..4).map(PlayerId) {
            assert_eq!(
                counsel.yields(p),
                expected.get(&p).copied().unwrap_or_default(),
                "seed {seed}, player {p}"
            );
        }
    }
}
