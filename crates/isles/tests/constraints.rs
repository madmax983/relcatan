//! The database itself refuses forbidden states, even when the engine is
//! bypassed and the relvars are changed directly: keys, foreign keys, CHECK
//! constraints and database assertions (the Golden Rule).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod rules_support;

use isles::rel::{int, relation, row, text};
use isles::schema::{
    CONNECTIVITY, CONSERVATION, KNOWLEDGE_COVERS_EVERY_HAND, KNOWLEDGE_IS_SOUND, heading,
    initial_knowledge, names as n,
};
use isles::{BuildingKind, Bundle, Game, Knowledge, PlayerId, Resource};
use relvar::constraints::ConstraintManagerError;
use relvar::{
    Assignment, Database, DatabaseError, InMemoryEngine, PersistentEngine, Relation, ScalarValue,
    Tuple,
};
use rules_support::{
    G, Geo, P0, P1, Scenario, b, first_legal, new_game, offer_line, offered_row, play_setup,
    snapshot,
};

const SEED: u64 = 47;

type Db = Database<InMemoryEngine>;

/// Applies `change` to the game's database, expects it to be refused, and
/// checks that nothing changed and the game plays on.
fn rejects(game: G, change: impl FnOnce(&mut Db) -> Result<(), DatabaseError>) -> DatabaseError {
    let before = snapshot(&game);
    let mut db = game.into_database();
    let err = match change(&mut db) {
        Ok(()) => panic!("the database accepted a forbidden state"),
        Err(e) => e,
    };
    let mut game = Game::from_database(db).unwrap();
    assert_eq!(
        snapshot(&game),
        before,
        "a refused change left a trace: {err}"
    );
    let (p, a) = first_legal(&game);
    game.apply(p, &a).unwrap();
    err
}

fn assertion(err: &DatabaseError, name: &str) {
    match err {
        DatabaseError::AssertionViolation(msg) => {
            assert!(msg.contains(name), "expected {name}, got {msg}");
        }
        other => panic!("expected assertion {name}, got {other:?}"),
    }
}

fn one(name: &'static str, t: Tuple) -> Relation {
    relation(heading(name), [t]).unwrap()
}

fn insert(db: &mut Db, name: &'static str, t: Tuple) -> Result<(), DatabaseError> {
    db.multiple_assign([(name, Assignment::Insert(one(name, t)))])
}

fn building(v: i64, p: i64, kind: BuildingKind) -> Tuple {
    row(&[
        int("vertex_id", v),
        int("player_id", p),
        text("kind", kind.name()),
    ])
    .unwrap()
}

/// `relvar` with `delta` added to `amount` in the tuples `pick` selects.
fn shifted(db: &Db, relvar: &'static str, pick: impl Fn(&Tuple) -> bool, delta: i64) -> Relation {
    let current = db.query(relvar).unwrap();
    let tuples: Vec<Tuple> = current
        .tuples()
        .map(|t| {
            let mut t = t.clone();
            if pick(&t) {
                let n = t.get_typed::<i64>("amount").unwrap();
                t.set("amount".to_string(), ScalarValue::Int(n + delta))
                    .unwrap();
            }
            t
        })
        .collect();
    relation(heading(relvar), tuples).unwrap()
}

fn is_resource(r: Resource) -> impl Fn(&Tuple) -> bool {
    move |t| isles::rel::text_of(t, "resource") == Some(r.name())
}

fn of_player(p: i64, r: Resource) -> impl Fn(&Tuple) -> bool {
    move |t| t.get_typed::<i64>("player_id") == Some(p) && is_resource(r)(t)
}

/// `KNOWN` replaced by what the table would know of `hand` (a `HAND`
/// relation) if it knew only each hand's size: so a direct change to the
/// hands is tested against the other constraints, not against the table's
/// knowledge.
fn vaguely_known(hand: &Relation) -> (&'static str, Assignment) {
    (
        n::KNOWN,
        Assignment::Replace(initial_knowledge(hand).unwrap()),
    )
}

fn set_up() -> G {
    let mut game = new_game(SEED, 3);
    play_setup(&mut game);
    game
}

// ---- assertions -----------------------------------------------------------------

#[test]
fn neighbouring_buildings_break_the_distance_rule() {
    let geo = Geo::new(SEED);
    let game = set_up();
    let v = game
        .buildings_of(P0, BuildingKind::Outpost)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let w = geo.neighbors(v)[0];
    let err = rejects(game, |db| {
        insert(db, n::BUILDING, building(w.0, 1, BuildingKind::Outpost))
    });
    assertion(&err, "distance_rule");
}

#[test]
fn there_is_exactly_one_storm() {
    let game = set_up();
    let storm = game.storm().unwrap();
    let other = i64::from(storm.0 == 0);
    let err = rejects(game, |db| {
        insert(db, n::STORM, row(&[int("tile_id", other)]).unwrap())
    });
    assertion(&err, "one_storm");
    let err = rejects(set_up(), |db| {
        db.multiple_assign([(
            n::STORM,
            Assignment::Replace(relation(heading(n::STORM), []).unwrap()),
        )])
    });
    assertion(&err, "one_storm");
}

#[test]
fn a_hand_never_goes_negative() {
    // Conservation holds (the bank gains the card the hand loses); the
    // CHECK constraint still refuses.
    let game = set_up();
    let err = rejects(game, |db| {
        let have = isles::rel::get_int(
            db.query(n::HAND)
                .unwrap()
                .tuples()
                .find(|t| of_player(0, Resource::Timber)(t))
                .unwrap(),
            "amount",
        )
        .unwrap();
        let hand = shifted(db, n::HAND, of_player(0, Resource::Timber), -have - 1);
        let bank = shifted(db, n::BANK, is_resource(Resource::Timber), have + 1);
        db.multiple_assign([
            (n::HAND, Assignment::Replace(hand)),
            (n::BANK, Assignment::Replace(bank)),
        ])
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::CheckConstraintViolation(_))
        ),
        "{err:?}"
    );
}

#[test]
fn cards_are_never_made_or_lost() {
    let err = rejects(set_up(), |db| {
        let bank = shifted(db, n::BANK, is_resource(Resource::Clay), 1);
        db.multiple_assign([(n::BANK, Assignment::Replace(bank))])
    });
    assertion(&err, CONSERVATION);
    let err = rejects(set_up(), |db| {
        let hand = shifted(db, n::HAND, of_player(1, Resource::Salt), 2);
        let known = vaguely_known(&hand);
        db.multiple_assign([(n::HAND, Assignment::Replace(hand)), known])
    });
    assertion(&err, CONSERVATION);
}

#[test]
fn a_card_moved_from_bank_to_hand_is_accepted() {
    // The positive control: the same kind of change, conserving cards.
    let game = set_up();
    let mut db = game.into_database();
    let hand = shifted(&db, n::HAND, of_player(1, Resource::Salt), 2);
    let bank = shifted(&db, n::BANK, is_resource(Resource::Salt), -2);
    let known = vaguely_known(&hand);
    db.multiple_assign([
        (n::HAND, Assignment::Replace(hand)),
        (n::BANK, Assignment::Replace(bank)),
        known,
    ])
    .unwrap();
    let game = Game::from_database(db).unwrap();
    rules_support::assert_conserved(&game);
}

// ---- public card knowledge ---------------------------------------------------------------

#[test]
fn a_hand_never_leaves_what_the_table_knows_of_it() {
    // After setup every card was seen: the table knows each hand exactly,
    // so even a conserving move from the bank contradicts it.
    let game = set_up();
    assert!(game.knowledge().unwrap().values().all(Knowledge::is_exact));
    let err = rejects(game, |db| {
        let hand = shifted(db, n::HAND, of_player(1, Resource::Salt), 2);
        let bank = shifted(db, n::BANK, is_resource(Resource::Salt), -2);
        db.multiple_assign([
            (n::HAND, Assignment::Replace(hand)),
            (n::BANK, Assignment::Replace(bank)),
        ])
    });
    assertion(&err, KNOWLEDGE_IS_SOUND);
    // Nor may the knowledge alone claim more than the hand holds.
    let err = rejects(set_up(), |db| {
        let known = db.query(n::KNOWN).unwrap();
        let tuples: Vec<Tuple> = known
            .tuples()
            .map(|t| {
                let mut t = t.clone();
                if of_player(0, Resource::Copper)(&t) {
                    let high = t.get_typed::<i64>("high").unwrap();
                    set(&mut t, "low", ScalarValue::Int(high + 1));
                    set(&mut t, "high", ScalarValue::Int(high + 1));
                }
                t
            })
            .collect();
        db.multiple_assign([(
            n::KNOWN,
            Assignment::Replace(relation(heading(n::KNOWN), tuples).unwrap()),
        )])
    });
    assertion(&err, KNOWLEDGE_IS_SOUND);
}

#[test]
fn the_table_knows_something_of_every_hand() {
    let err = rejects(set_up(), |db| {
        let known = db
            .query(n::KNOWN)
            .unwrap()
            .restrict(|t| !of_player(2, Resource::Grain)(t));
        db.multiple_assign([(n::KNOWN, Assignment::Replace(known))])
    });
    assertion(&err, KNOWLEDGE_COVERS_EVERY_HAND);
}

#[test]
fn known_bounds_are_ordered_and_never_negative() {
    // Widening a bound is sound, but a low above its high or below zero is
    // no interval at all.
    for (low, high) in [(2, 1), (-1, 5)] {
        let err = rejects(set_up(), |db| {
            let known = db.query(n::KNOWN).unwrap();
            let tuples: Vec<Tuple> = known
                .tuples()
                .map(|t| {
                    let mut t = t.clone();
                    if of_player(1, Resource::Timber)(&t) {
                        set(&mut t, "low", ScalarValue::Int(low));
                        set(&mut t, "high", ScalarValue::Int(high));
                    }
                    t
                })
                .collect();
            db.multiple_assign([(
                n::KNOWN,
                Assignment::Replace(relation(heading(n::KNOWN), tuples).unwrap()),
            )])
        });
        check_violation(&err);
    }
}

#[test]
fn widening_what_the_table_knows_is_accepted() {
    // The positive control: knowing less is always sound.
    let game = set_up();
    let mut db = game.into_database();
    let known = vaguely_known(&db.query(n::HAND).unwrap());
    db.multiple_assign([known]).unwrap();
    let game = Game::from_database(db).unwrap();
    let total = game.hand(PlayerId(1)).unwrap().total();
    assert_eq!(
        game.known(PlayerId(1)).unwrap(),
        Knowledge::vague(total).tightened(total)
    );
    assert_eq!(game.known(PlayerId(1)).unwrap().low, Bundle::EMPTY);
}

#[test]
fn a_causeway_must_connect_to_its_owner() {
    let geo = Geo::new(SEED);
    let game = set_up();
    let mine: Vec<_> = game
        .buildings_of(P0, BuildingKind::Outpost)
        .unwrap()
        .into_iter()
        .collect();
    let near = geo.closed(&mine.iter().copied().collect());
    let far = geo
        .island
        .sides
        .iter()
        .find(|s| {
            !near.contains(&s.a)
                && !near.contains(&s.b)
                && !game
                    .database()
                    .query(n::CAUSEWAY)
                    .unwrap()
                    .tuples()
                    .any(|t| t.get_typed::<i64>("edge_id") == Some(s.id.0))
        })
        .unwrap()
        .id;
    let err = rejects(game, |db| {
        insert(
            db,
            n::CAUSEWAY,
            row(&[int("edge_id", far.0), int("player_id", 0)]).unwrap(),
        )
    });
    assertion(&err, CONNECTIVITY);
}

#[test]
fn a_causeway_with_no_building_at_all_is_disconnected() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let err = rejects(Scenario::new(SEED, 2).outpost(c[0], P0).build(), |db| {
        insert(
            db,
            n::CAUSEWAY,
            row(&[int("edge_id", geo.edge(c[0], c[1]).0), int("player_id", 1)]).unwrap(),
        )
    });
    assertion(&err, CONNECTIVITY);
}

fn deck_card(db: &Db) -> i64 {
    db.query(n::DECK)
        .unwrap()
        .tuples()
        .next()
        .unwrap()
        .get_typed::<i64>("card_id")
        .unwrap()
}

#[test]
fn a_charter_is_never_both_in_the_deck_and_held() {
    let err = rejects(set_up(), |db| {
        let card = deck_card(db);
        insert(
            db,
            n::HELD,
            row(&[
                int("card_id", card),
                int("player_id", 0),
                int("bought_turn", 1),
            ])
            .unwrap(),
        )
    });
    assertion(&err, "deck_and_hands_disjoint");
}

#[test]
fn a_charter_is_never_both_held_and_played() {
    let game = Scenario::new(SEED, 2)
        .held(isles::CharterKind::Warden, P1, 1)
        .build();
    let err = rejects(game, |db| {
        let card = db
            .query(n::HELD)
            .unwrap()
            .tuples()
            .next()
            .unwrap()
            .get_typed::<i64>("card_id")
            .unwrap();
        insert(
            db,
            n::PLAYED,
            row(&[
                int("card_id", card),
                int("player_id", 1),
                int("played_turn", 2),
            ])
            .unwrap(),
        )
    });
    assertion(&err, "held_and_played_disjoint");
}

#[test]
fn a_charter_never_vanishes() {
    let err = rejects(set_up(), |db| {
        let card = deck_card(db);
        db.delete(n::DECK, |t| t.get_typed::<i64>("card_id") == Some(card))
            .map(|_| ())
    });
    assertion(&err, "every_charter_somewhere");
}

#[test]
fn six_outposts_are_too_many() {
    let geo = Geo::new(SEED);
    let spots = geo.spread(6, &std::collections::BTreeSet::new());
    let mut s = Scenario::new(SEED, 2);
    for &v in &spots[..5] {
        s = s.outpost(v, P0);
    }
    let game = s.build();
    let err = rejects(game, |db| {
        insert(
            db,
            n::BUILDING,
            building(spots[5].0, 0, BuildingKind::Outpost),
        )
    });
    assertion(&err, "outpost_limit");
}

#[test]
fn five_citadels_are_too_many() {
    let geo = Geo::new(SEED);
    let spots = geo.spread(5, &std::collections::BTreeSet::new());
    let mut s = Scenario::new(SEED, 2);
    for &v in &spots[..4] {
        s = s.citadel(v, P0);
    }
    let err = rejects(s.build(), |db| {
        insert(
            db,
            n::BUILDING,
            building(spots[4].0, 0, BuildingKind::Citadel),
        )
    });
    assertion(&err, "citadel_limit");
}

#[test]
fn sixteen_causeways_are_too_many() {
    let geo = Geo::new(SEED);
    let c = geo.centre().corners;
    let mut reached = vec![c[0]];
    let mut edges = Vec::new();
    let mut i = 0;
    while edges.len() < 16 {
        let at = reached[i];
        for w in geo.neighbors(at) {
            if edges.len() < 16 && !reached.contains(&w) {
                reached.push(w);
                edges.push(geo.edge(at, w));
            }
        }
        i += 1;
    }
    let mut s = Scenario::new(SEED, 2).outpost(c[0], P0);
    for &e in &edges[..15] {
        s = s.causeway(e, P0);
    }
    let err = rejects(s.build(), |db| {
        insert(
            db,
            n::CAUSEWAY,
            row(&[int("edge_id", edges[15].0), int("player_id", 0)]).unwrap(),
        )
    });
    assertion(&err, "causeway_limit");
}

#[test]
fn there_is_at_most_one_winner() {
    let err = rejects(set_up(), |db| {
        let two = relation(
            heading(n::WINNER),
            [
                row(&[int("player_id", 0)]).unwrap(),
                row(&[int("player_id", 1)]).unwrap(),
            ],
        )
        .unwrap();
        db.multiple_assign([(n::WINNER, Assignment::Replace(two))])
    });
    assertion(&err, "one_winner");
}

#[test]
fn there_is_exactly_one_turn_state() {
    let game = set_up();
    let mut second = rules_support::game_row(&game.turn_state().unwrap());
    second
        .set("game_id".to_string(), ScalarValue::Int(2))
        .unwrap();
    let err = rejects(game, |db| insert(db, n::GAME, second));
    assertion(&err, "one_game");
}

#[test]
fn every_player_has_a_hand_row_for_every_resource() {
    let err = rejects(set_up(), |db| {
        // Move player 2's copper row into the bank so cards are conserved.
        let copper = isles::rel::get_int(
            db.query(n::HAND)
                .unwrap()
                .tuples()
                .find(|t| of_player(2, Resource::Copper)(t))
                .unwrap(),
            "amount",
        )
        .unwrap();
        let hand = db
            .query(n::HAND)
            .unwrap()
            .restrict(|t| !of_player(2, Resource::Copper)(t));
        let bank = shifted(db, n::BANK, is_resource(Resource::Copper), copper);
        db.multiple_assign([
            (n::HAND, Assignment::Replace(hand)),
            (n::BANK, Assignment::Replace(bank)),
        ])
    });
    assertion(&err, "hands_name_seated_players");
}

// ---- keys, foreign keys and CHECKs ----------------------------------------------------

#[test]
fn one_building_per_corner() {
    let game = set_up();
    let v = game
        .buildings_of(P0, BuildingKind::Outpost)
        .unwrap()
        .into_iter()
        .next()
        .unwrap();
    let err = rejects(game, |db| {
        db.insert(n::BUILDING, building(v.0, 1, BuildingKind::Citadel))
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::PrimaryKeyViolation)
        ),
        "{err:?}"
    );
}

#[test]
fn pieces_stand_on_the_board_and_belong_to_players() {
    let err = rejects(set_up(), |db| {
        db.insert(n::BUILDING, building(99, 0, BuildingKind::Outpost))
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::ForeignKeyViolation(_))
        ),
        "{err:?}"
    );
    let err = rejects(set_up(), |db| {
        db.insert(
            n::CAUSEWAY,
            row(&[int("edge_id", 0), int("player_id", 7)]).unwrap(),
        )
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::ForeignKeyViolation(_))
        ),
        "{err:?}"
    );
}

#[test]
fn unknown_building_kinds_and_bad_dice_are_refused() {
    let err = rejects(set_up(), |db| {
        db.insert(
            n::BUILDING,
            row(&[
                int("vertex_id", 0),
                int("player_id", 0),
                text("kind", "tower"),
            ])
            .unwrap(),
        )
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::CheckConstraintViolation(_))
        ),
        "{err:?}"
    );
    let err = rejects(set_up(), |db| {
        db.insert(
            n::DICE,
            row(&[int("game_id", 1), int("d1", 7), int("d2", 1)]).unwrap(),
        )
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::CheckConstraintViolation(_))
        ),
        "{err:?}"
    );
}

// ---- the turn state -----------------------------------------------------------------

/// Replaces the `GAME` tuple with `game`'s turn state changed by `f`.
fn replace_turn(
    db: &mut Db,
    game_row: Tuple,
    f: impl FnOnce(&mut Tuple),
) -> Result<(), DatabaseError> {
    let mut t = game_row;
    f(&mut t);
    db.multiple_assign([(n::GAME, Assignment::Replace(one(n::GAME, t)))])
}

fn turn_row(game: &G) -> Tuple {
    rules_support::game_row(&game.turn_state().unwrap())
}

fn set(t: &mut Tuple, attr: &str, v: ScalarValue) {
    t.set(attr.to_string(), v).unwrap();
}

fn check_violation(err: &DatabaseError) {
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::CheckConstraintViolation(_))
        ),
        "{err:?}"
    );
}

#[test]
fn dice_are_shown_only_once_the_turn_has_rolled() {
    // After setup the first turn waits for its roll: no dice yet.
    let err = rejects(set_up(), |db| {
        insert(db, n::DICE, rules_support::dice_row(3, 4))
    });
    assertion(&err, "dice_only_once_rolled");
}

#[test]
fn a_rolled_turn_shows_its_dice() {
    let game = set_up();
    let row = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, row, |t| {
            set(t, "phase", ScalarValue::String("main".into()));
            set(t, "rolled", ScalarValue::Bool(true));
        })
    });
    assertion(&err, "rolled_turn_has_dice");
}

#[test]
fn the_roll_phase_has_not_rolled() {
    let game = set_up();
    let row = turn_row(&game);
    let err = rejects(game, |db| {
        insert(db, n::DICE, rules_support::dice_row(3, 4))?;
        replace_turn(db, row, |t| set(t, "rolled", ScalarValue::Bool(true)))
    });
    // The two statements are separate: the first is already refused.
    assertion(&err, "dice_only_once_rolled");
    let game = set_up();
    let row = turn_row(&game);
    let err = rejects(game, |db| {
        let mut t = row;
        set(&mut t, "rolled", ScalarValue::Bool(true));
        db.multiple_assign([
            (n::GAME, Assignment::Replace(one(n::GAME, t))),
            (
                n::DICE,
                Assignment::Insert(one(n::DICE, rules_support::dice_row(3, 4))),
            ),
        ])
    });
    assertion(&err, "roll_phase_not_rolled");
}

#[test]
fn a_winner_is_named_only_once_the_game_is_over() {
    let err = rejects(set_up(), |db| {
        insert(db, n::WINNER, row(&[int("player_id", 0)]).unwrap())
    });
    assertion(&err, "winner_only_when_over");
    let game = set_up();
    let turn = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, turn, |t| {
            set(t, "phase", ScalarValue::String("over".into()));
        })
    });
    assertion(&err, "over_has_a_winner");
}

#[test]
fn discards_are_owed_only_in_the_discard_phase() {
    let err = rejects(set_up(), |db| {
        insert(
            db,
            n::DISCARD_DUE,
            row(&[int("player_id", 0), int("amount", 4)]).unwrap(),
        )
    });
    assertion(&err, "discards_only_in_discard_phase");
    let game = set_up();
    let turn = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, turn, |t| {
            set(t, "phase", ScalarValue::String("discard".into()));
        })
    });
    assertion(&err, "discard_phase_has_discards");
}

#[test]
fn free_causeways_are_owed_only_in_their_phase() {
    let game = set_up();
    let row = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, row, |t| set(t, "free_causeways", ScalarValue::Int(2)))
    });
    assertion(&err, "free_causeways_only_in_their_phase");
}

#[test]
fn phases_awards_and_terrains_are_known_names() {
    let game = set_up();
    let turn = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, turn, |t| {
            set(t, "phase", ScalarValue::String("bogus".into()));
        })
    });
    check_violation(&err);
    let game = set_up();
    let turn = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, turn, |t| set(t, "setup_step", ScalarValue::Int(-1)))
    });
    check_violation(&err);
    let err = rejects(set_up(), |db| {
        insert(
            db,
            n::AWARD,
            row(&[text("award", "bogus"), int("player_id", 0)]).unwrap(),
        )
    });
    check_violation(&err);
    let err = rejects(set_up(), |db| {
        let tiles = db.query(n::TILE)?;
        let lava: Vec<Tuple> = tiles
            .tuples()
            .map(|t| {
                let mut t = t.clone();
                set(&mut t, "terrain", ScalarValue::String("lava".into()));
                t
            })
            .collect();
        db.multiple_assign([(
            n::TILE,
            Assignment::Replace(relation(heading(n::TILE), lava).unwrap()),
        )])
    });
    check_violation(&err);
}

// ---- trade offers -------------------------------------------------------------------

/// Player 0 (main phase, 2 timber) has offered player 1 (2 grain) a timber
/// for a grain.
fn pending_offer() -> G {
    Scenario::new(SEED, 3)
        .hand(P0, b(&[(Resource::Timber, 2)]))
        .hand(P1, b(&[(Resource::Grain, 2)]))
        .offer(P1, b(&[(Resource::Timber, 1)]), b(&[(Resource::Grain, 1)]))
        .build()
}

/// Player 0 to play in the main phase, no offer made.
fn main_phase() -> G {
    Scenario::new(SEED, 3).build()
}

fn offer_row(responder: i64) -> Tuple {
    row(&[int("game_id", 1), int("responder", responder)]).unwrap()
}

#[test]
fn a_pending_offer_needs_the_offer_phase() {
    let err = rejects(main_phase(), |db| {
        db.multiple_assign([
            (n::OFFER, Assignment::Insert(one(n::OFFER, offer_row(1)))),
            (
                n::OFFER_LINE,
                Assignment::Insert(
                    relation(
                        heading(n::OFFER_LINE),
                        [
                            offer_line("give", Resource::Timber, 1),
                            offer_line("get", Resource::Grain, 1),
                        ],
                    )
                    .unwrap(),
                ),
            ),
            (
                n::OFFERED,
                Assignment::Insert(one(n::OFFERED, offered_row(1, P1))),
            ),
        ])
    });
    assertion(&err, "offer_only_in_offer_phase");
}

#[test]
fn the_offer_phase_waits_on_an_offer() {
    let game = main_phase();
    let turn = turn_row(&game);
    let err = rejects(game, |db| {
        replace_turn(db, turn, |t| {
            set(t, "phase", ScalarValue::String("offer".into()));
        })
    });
    assertion(&err, "offer_phase_has_an_offer");
    // Nor may the offer be withdrawn while the phase waits on it.
    let err = rejects(pending_offer(), |db| {
        db.multiple_assign([
            (
                n::OFFER_LINE,
                Assignment::Replace(relation(heading(n::OFFER_LINE), []).unwrap()),
            ),
            (
                n::OFFER,
                Assignment::Replace(relation(heading(n::OFFER), []).unwrap()),
            ),
        ])
    });
    assertion(&err, "offer_phase_has_an_offer");
}

#[test]
fn offer_lines_need_an_offer() {
    let err = rejects(main_phase(), |db| {
        insert(db, n::OFFER_LINE, offer_line("give", Resource::Clay, 1))
    });
    assert!(
        matches!(
            err,
            DatabaseError::Constraint(ConstraintManagerError::ForeignKeyViolation(_))
        ),
        "{err:?}"
    );
}

#[test]
fn an_offer_gives_and_asks_something() {
    for (side, r, name) in [
        ("give", Resource::Timber, "offer_gives_something"),
        ("get", Resource::Grain, "offer_asks_something"),
    ] {
        let err = rejects(pending_offer(), |db| {
            db.multiple_assign([(
                n::OFFER_LINE,
                Assignment::Delete(one(n::OFFER_LINE, offer_line(side, r, 1))),
            )])
        });
        assertion(&err, name);
    }
}

#[test]
fn no_resource_is_on_both_sides_of_an_offer() {
    let err = rejects(pending_offer(), |db| {
        insert(db, n::OFFER_LINE, offer_line("get", Resource::Timber, 1))
    });
    assertion(&err, "offer_sides_disjoint");
}

/// Regression: a pending offer could give more than the proposer held, so
/// the listed `AcceptTrade` failed and its error showed the proposer's hand.
#[test]
fn an_offer_gives_only_what_the_proposer_holds() {
    let err = rejects(pending_offer(), |db| {
        insert(db, n::OFFER_LINE, offer_line("give", Resource::Clay, 1))
    });
    assertion(&err, "offer_within_the_proposers_hand");
    let built = Scenario::new(SEED, 2)
        .hand(P0, b(&[(Resource::Timber, 1)]))
        .hand(P1, b(&[(Resource::Grain, 1)]))
        .offer(P1, b(&[(Resource::Timber, 3)]), b(&[(Resource::Grain, 1)]))
        .try_build();
    assert!(
        built.is_err(),
        "an offer beyond the proposer's hand was stored"
    );
}

#[test]
fn offer_sides_are_known_and_amounts_positive() {
    for line in [
        offer_line("maybe", Resource::Clay, 1),
        offer_line("give", Resource::Clay, 0),
        offer_line("get", Resource::Clay, -2),
    ] {
        let err = rejects(pending_offer(), |db| insert(db, n::OFFER_LINE, line));
        check_violation(&err);
    }
}

#[test]
fn at_most_three_offers_a_turn() {
    let err = rejects(main_phase(), |db| {
        insert(db, n::OFFERED, offered_row(4, P1))
    });
    check_violation(&err);
}

#[test]
fn offers_go_to_other_players() {
    let err = rejects(main_phase(), |db| {
        insert(db, n::OFFERED, offered_row(1, P0))
    });
    assertion(&err, "offered_to_other_players");
}

#[test]
fn the_pending_offer_is_counted() {
    let err = rejects(pending_offer(), |db| {
        db.multiple_assign([(
            n::OFFERED,
            Assignment::Replace(relation(heading(n::OFFERED), []).unwrap()),
        )])
    });
    assertion(&err, "offer_is_counted");
}

#[test]
fn offers_are_counted_only_after_the_roll() {
    // After setup the first turn waits for its roll.
    let err = rejects(set_up(), |db| insert(db, n::OFFERED, offered_row(1, P1)));
    assertion(&err, "offers_only_after_the_roll");
}

// ---- reopened saves ---------------------------------------------------------------------

#[test]
fn a_resumed_save_still_enforces_the_closure_assertions() {
    let dir = tempfile::tempdir().unwrap();
    {
        let mut game = Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 2),
        )
        .unwrap();
        let (p, a) = {
            let p = game.awaiting().unwrap()[0];
            (p, game.legal_actions(p).unwrap()[0].clone())
        };
        game.apply(p, &a).unwrap();
    }
    let game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    let mut db = game.into_database();
    let current = db.query(n::BANK).unwrap();
    let tuples: Vec<Tuple> = current
        .tuples()
        .map(|t| {
            let mut t = t.clone();
            t.set("amount".to_string(), ScalarValue::Int(20)).unwrap();
            t
        })
        .collect();
    let bank = relation(heading(n::BANK), tuples).unwrap();
    let err = db
        .multiple_assign([(n::BANK, Assignment::Replace(bank))])
        .unwrap_err();
    assertion(&err, CONSERVATION);
}

#[test]
fn a_save_opened_without_the_engine_refuses_every_change() {
    // Relvar stores only the closure assertions' names: a database opened
    // without registering them refuses changes rather than skipping checks.
    let dir = tempfile::tempdir().unwrap();
    {
        Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 2),
        )
        .unwrap();
    }
    let mut db = Database::new(PersistentEngine::open(dir.path()).unwrap());
    let err = db
        .multiple_assign([(
            n::STORM,
            Assignment::Replace(
                relation(heading(n::STORM), [row(&[int("tile_id", 3)]).unwrap()]).unwrap(),
            ),
        )])
        .unwrap_err();
    assert!(
        matches!(err, DatabaseError::UnregisteredAssertion(_)),
        "{err:?}"
    );
    // The game itself registers them and plays on.
    let mut game = Game::from_database(db).unwrap();
    let p = game.awaiting().unwrap()[0];
    let a = game.legal_actions(p).unwrap()[0].clone();
    game.apply(p, &a).unwrap();
}

#[test]
fn a_save_missing_assertions_gets_them_back() {
    // A save written before an assertion existed (or interrupted while it
    // was created) is brought up to the current schema when it is resumed.
    let dir = tempfile::tempdir().unwrap();
    {
        let game = Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 2),
        )
        .unwrap();
        let mut db = game.into_database();
        assert!(db.remove_assertion("one_storm").unwrap());
        assert!(db.remove_assertion(CONSERVATION).unwrap());
    }
    let game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    let mut db = game.into_database();
    assert!(
        db.declarative_assertions()
            .iter()
            .any(|a| a.name() == "one_storm")
    );
    assert!(db.assertions().iter().any(|a| a.name() == CONSERVATION));
    // A second storm, on whichever of tiles 0 and 1 is free.
    let tile = db.query(n::STORM).unwrap().tuples().next().unwrap().clone();
    let free = i64::from(tile.get_typed::<i64>("tile_id") == Some(0));
    let other = row(&[int("tile_id", free)]).unwrap();
    let err = db
        .multiple_assign([(n::STORM, Assignment::Insert(one(n::STORM, other)))])
        .unwrap_err();
    assertion(&err, "one_storm");
}

#[test]
fn a_half_created_save_is_refused_as_incomplete() {
    // Relvars created, but the crash came before the game was written.
    let dir = tempfile::tempdir().unwrap();
    {
        let mut db = Database::new(PersistentEngine::open(dir.path()).unwrap());
        isles::schema::create(&mut db).unwrap();
    }
    let err = Game::resume(PersistentEngine::open(dir.path()).unwrap())
        .err()
        .unwrap();
    assert!(
        matches!(&err, isles::GameError::Corrupt(m) if m.contains("incomplete")),
        "{err:?}"
    );
}

/// The assertions that mention the relvars added with trade offers.
const OFFER_ASSERTIONS: [&str; 9] = [
    "offer_only_in_offer_phase",
    "offer_phase_has_an_offer",
    "offer_gives_something",
    "offer_asks_something",
    "offer_sides_disjoint",
    "offer_within_the_proposers_hand",
    "offered_to_other_players",
    "offer_is_counted",
    "offers_only_after_the_roll",
];

#[test]
fn regression_a_migration_interrupted_after_creating_known_is_filled_on_resume() {
    // Creating KNOWN and filling it are two durable statements; a resume
    // stopped between them leaves KNOWN empty, and the next resume must
    // still fill it rather than refuse the save for good.
    let dir = tempfile::tempdir().unwrap();
    let hands = {
        let mut game = Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 3),
        )
        .unwrap();
        for _ in 0..30 {
            let p = game.awaiting().unwrap()[0];
            let a = game.legal_actions(p).unwrap()[0].clone();
            game.apply(p, &a).unwrap();
        }
        let hands: Vec<Bundle> = (0..3).map(|i| game.hand(PlayerId(i)).unwrap()).collect();
        let mut db = game.into_database();
        for name in [KNOWLEDGE_IS_SOUND, KNOWLEDGE_COVERS_EVERY_HAND] {
            assert!(db.remove_assertion(name).unwrap(), "{name}");
        }
        db.drop_relvar(n::KNOWN).unwrap();
        // The interrupted migration: KNOWN created, never filled.
        db.create_relvar(n::KNOWN, heading(n::KNOWN)).unwrap();
        hands
    };
    for _ in 0..2 {
        let game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
        let known = game.knowledge().unwrap();
        for (i, hand) in hands.iter().enumerate() {
            assert_eq!(known[&PlayerId(i as i64)], Knowledge::vague(hand.total()));
        }
    }
}

#[test]
fn a_save_from_before_public_knowledge_gets_the_known_relvar() {
    // An older save has no KNOWN relvar and neither knowledge assertion;
    // resuming creates it from public information alone: each hand's size.
    let dir = tempfile::tempdir().unwrap();
    let hands = {
        let mut game = Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 3),
        )
        .unwrap();
        // Past setup, into the first turns, with the first legal move.
        for _ in 0..30 {
            let p = game.awaiting().unwrap()[0];
            let a = game.legal_actions(p).unwrap()[0].clone();
            game.apply(p, &a).unwrap();
        }
        let hands: Vec<Bundle> = (0..3).map(|i| game.hand(PlayerId(i)).unwrap()).collect();
        let mut db = game.into_database();
        for name in [KNOWLEDGE_IS_SOUND, KNOWLEDGE_COVERS_EVERY_HAND] {
            assert!(db.remove_assertion(name).unwrap(), "{name}");
        }
        db.drop_relvar(n::KNOWN).unwrap();
        hands
    };
    let mut game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    assert!(game.database().relvar_exists(n::KNOWN));
    let known = game.knowledge().unwrap();
    assert_eq!(known.len(), hands.len());
    for (i, hand) in hands.iter().enumerate() {
        let k = known[&PlayerId(i as i64)];
        assert_eq!(k, Knowledge::vague(hand.total()), "player {i}");
        assert!(k.contains(hand));
    }
    let declared: Vec<String> = game
        .database()
        .declarative_assertions()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    for name in [KNOWLEDGE_IS_SOUND, KNOWLEDGE_COVERS_EVERY_HAND] {
        assert!(declared.iter().any(|d| d == name), "{name}");
    }
    // The resumed game plays on, keeping its knowledge sound.
    for _ in 0..40 {
        let p = game.awaiting().unwrap()[0];
        let a = game.legal_actions(p).unwrap()[0].clone();
        game.apply(p, &a).unwrap();
        for (p, k) in game.knowledge().unwrap() {
            assert!(k.contains(&game.hand(p).unwrap()));
        }
    }
    // And the new constraints are enforced on it.
    let mut db = game.into_database();
    let err = db
        .multiple_assign([(
            n::KNOWN,
            Assignment::Replace(relation(heading(n::KNOWN), []).unwrap()),
        )])
        .unwrap_err();
    assertion(&err, KNOWLEDGE_COVERS_EVERY_HAND);
}

#[test]
fn a_save_from_before_trade_offers_gets_the_offer_relvars() {
    // An older save has neither the offer relvars nor their assertions, and
    // its CHECK constraints do not know the offer phase.
    let dir = tempfile::tempdir().unwrap();
    {
        let mut game = Game::create(
            PersistentEngine::open(dir.path()).unwrap(),
            &rules_support::config(SEED, 2),
        )
        .unwrap();
        while game.turn_state().unwrap().phase != isles::Phase::Main {
            let p = game.awaiting().unwrap()[0];
            let a = isles::bot::choose(&game, p).unwrap();
            if matches!(a, isles::Action::OfferTrade { .. }) {
                break;
            }
            game.apply(p, &a).unwrap();
        }
        let mut db = game.into_database();
        for name in OFFER_ASSERTIONS {
            assert!(db.remove_assertion(name).unwrap(), "{name}");
        }
        for name in [n::DECLINED, n::OFFER_LINE, n::OFFER, n::OFFERED] {
            db.drop_relvar(name).unwrap();
        }
        assert_eq!(
            db.declarative_assertions().len() + OFFER_ASSERTIONS.len(),
            isles::schema::declarative_assertions().len()
        );
    }
    let mut game = Game::resume(PersistentEngine::open(dir.path()).unwrap()).unwrap();
    for name in [n::OFFER, n::OFFER_LINE, n::OFFERED, n::DECLINED] {
        assert!(game.database().relvar_exists(name), "{name}");
        assert_eq!(game.database().query(name).unwrap().cardinality(), 0);
    }
    let declared: Vec<String> = game
        .database()
        .declarative_assertions()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    for name in OFFER_ASSERTIONS {
        assert!(declared.iter().any(|d| d == name), "{name}");
    }
    // The resumed game plays an offer through, phase and all.
    let state = game.turn_state().unwrap();
    assert_eq!(state.phase, isles::Phase::Main);
    let p = state.current;
    let hand = game.hand(p).unwrap();
    let give = Resource::ALL.into_iter().find(|&r| hand[r] > 0).unwrap();
    let get = Resource::ALL.into_iter().find(|&r| r != give).unwrap();
    let other = isles::PlayerId(1 - p.0);
    game.apply(
        p,
        &isles::Action::OfferTrade {
            with: other,
            give: isles::Bundle::of(give, 1),
            get: isles::Bundle::of(get, 1),
        },
    )
    .unwrap();
    assert_eq!(game.turn_state().unwrap().phase, isles::Phase::Offer);
    game.apply(other, &isles::Action::DeclineTrade).unwrap();
    // And the new constraints are enforced on it.
    let mut db = game.into_database();
    let err = db
        .multiple_assign([(
            n::OFFERED,
            Assignment::Insert(one(n::OFFERED, offered_row(4, other))),
        )])
        .unwrap_err();
    check_violation(&err);
}
