//! The database schema: every relvar of a game, its keys and foreign keys,
//! and the database assertions that make illegal states unrepresentable.
//!
//! See `docs/schema.md` for the diagram. Three kinds of rule live here:
//!
//! - **keys and foreign keys**: one building per vertex, one causeway per
//!   edge, every piece owned by a seated player, every card in the deck;
//! - **CHECK constraints**: counts are never negative, kinds are known names;
//! - **database assertions** (TTM RM Prescription 23, the Golden Rule),
//!   checked after every statement: the distance rule between outposts,
//!   piece limits, exactly one storm, the charter deck partition, the shape
//!   of a pending trade offer, public card knowledge that never contradicts
//!   a hand, resource conservation and causeway connectivity.
//!
//! The engine checks every rule itself first, to report a helpful error;
//! the database is the backstop that makes a bug in the engine fail loudly
//! instead of corrupting a game.

use std::collections::{BTreeMap, BTreeSet};

use relvar::algebra::Aggregation;
use relvar::constraints::{
    AssertionCondition, CandidateKey, CheckConstraint, CheckConstraints, CmpOp,
    ConstraintExpression, DatabaseAssertion, DeclarativeAssertion, ForeignKey,
    ForeignKeyConstraints, KeyConstraints, PrimaryKey, ValueOrRef,
};
use relvar::{Database, Query, RelationType, ScalarType, ScalarValue, StorageEngine};

use crate::action::Phase;
use crate::domain::{Award, BuildingKind, CharterKind, PlayerId, Resource, Terrain, cost};
use crate::error::{AlgebraExt, Result};
use crate::knowledge::Knowledge;
use crate::rel::{get_count, get_int, get_text, int, relation, relation_type, row, text};

/// Attribute type shorthand for the schema table.
#[derive(Debug, Clone, Copy)]
enum Ty {
    Int,
    Text,
    Bool,
}

impl Ty {
    const fn scalar(self) -> ScalarType {
        match self {
            Self::Int => ScalarType::Int,
            Self::Text => ScalarType::String,
            Self::Bool => ScalarType::Bool,
        }
    }
}

/// A foreign key: `(attributes, referenced relvar, referenced attributes)`.
type Fk = (
    &'static [&'static str],
    &'static str,
    &'static [&'static str],
);

/// One relvar's definition.
struct Def {
    name: &'static str,
    attrs: &'static [(&'static str, Ty)],
    key: &'static [&'static str],
    alternate_keys: &'static [&'static [&'static str]],
    foreign_keys: &'static [Fk],
}

use Ty::{Bool, Int, Text};

/// Relvar names.
pub mod names {
    /// The five resources.
    pub const RESOURCE: &str = "RESOURCE";
    /// Which resource each producing terrain yields.
    pub const TERRAIN_YIELD: &str = "TERRAIN_YIELD";
    /// The hexes.
    pub const TILE: &str = "TILE";
    /// Number tokens of the producing hexes.
    pub const TILE_TOKEN: &str = "TILE_TOKEN";
    /// Corners.
    pub const VERTEX: &str = "VERTEX";
    /// Which corners each hex has.
    pub const TILE_VERTEX: &str = "TILE_VERTEX";
    /// Sides.
    pub const EDGE: &str = "EDGE";
    /// Each side's two ends.
    pub const EDGE_END: &str = "EDGE_END";
    /// Corners one side apart (both directions).
    pub const NEIGHBOR: &str = "NEIGHBOR";
    /// Corners with a 3:1 harbor.
    pub const HARBOR_ANY: &str = "HARBOR_ANY";
    /// Corners with a 2:1 harbor and its resource.
    pub const HARBOR_SPECIAL: &str = "HARBOR_SPECIAL";
    /// The players.
    pub const PLAYER: &str = "PLAYER";
    /// Cards in each player's hand, per resource.
    pub const HAND: &str = "HAND";
    /// What the whole table knows about each hand: per player and
    /// resource, the hand holds between `low` and `high` cards of it.
    pub const KNOWN: &str = "KNOWN";
    /// Cards in the bank, per resource.
    pub const BANK: &str = "BANK";
    /// Outposts and citadels.
    pub const BUILDING: &str = "BUILDING";
    /// Causeways.
    pub const CAUSEWAY: &str = "CAUSEWAY";
    /// Where the storm is.
    pub const STORM: &str = "STORM";
    /// Every charter card.
    pub const CHARTER: &str = "CHARTER";
    /// Undrawn charters, with their place in the pile.
    pub const DECK: &str = "DECK";
    /// Charters in players' hands.
    pub const HELD: &str = "HELD";
    /// Charters played.
    pub const PLAYED: &str = "PLAYED";
    /// Who holds each award.
    pub const AWARD: &str = "AWARD";
    /// The turn state (one tuple).
    pub const GAME: &str = "GAME";
    /// The last roll (empty until the first roll of a turn).
    pub const DICE: &str = "DICE";
    /// Players who still owe a discard after a 7.
    pub const DISCARD_DUE: &str = "DISCARD_DUE";
    /// The winner (empty while the game runs).
    pub const WINNER: &str = "WINNER";
    /// The game log.
    pub const LOG: &str = "LOG";
    /// The pending trade offer and whom it is made to (empty unless the
    /// phase is `offer`).
    pub const OFFER: &str = "OFFER";
    /// The pending offer's cards: what the proposer gives and what they get.
    pub const OFFER_LINE: &str = "OFFER_LINE";
    /// The offers the current player has made this turn, numbered.
    pub const OFFERED: &str = "OFFERED";
    /// The cards of the offers declined this turn, by offer number. Kept
    /// so that a resumed game still knows what was refused.
    pub const DECLINED: &str = "DECLINED";
}

use names as n;

const DEFS: &[Def] = &[
    Def {
        name: n::RESOURCE,
        attrs: &[("resource", Text)],
        key: &["resource"],
        alternate_keys: &[],
        foreign_keys: &[],
    },
    Def {
        name: n::TERRAIN_YIELD,
        attrs: &[("terrain", Text), ("resource", Text)],
        key: &["terrain"],
        alternate_keys: &[&["resource"]],
        foreign_keys: &[(&["resource"], n::RESOURCE, &["resource"])],
    },
    Def {
        name: n::TILE,
        attrs: &[("tile_id", Int), ("q", Int), ("r", Int), ("terrain", Text)],
        key: &["tile_id"],
        alternate_keys: &[&["q", "r"]],
        foreign_keys: &[],
    },
    Def {
        name: n::TILE_TOKEN,
        attrs: &[("tile_id", Int), ("token", Int)],
        key: &["tile_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["tile_id"], n::TILE, &["tile_id"])],
    },
    Def {
        name: n::VERTEX,
        attrs: &[("vertex_id", Int), ("x", Int), ("y", Int)],
        key: &["vertex_id"],
        alternate_keys: &[&["x", "y"]],
        foreign_keys: &[],
    },
    Def {
        name: n::TILE_VERTEX,
        attrs: &[("tile_id", Int), ("vertex_id", Int)],
        key: &["tile_id", "vertex_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["tile_id"], n::TILE, &["tile_id"]),
            (&["vertex_id"], n::VERTEX, &["vertex_id"]),
        ],
    },
    Def {
        name: n::EDGE,
        attrs: &[("edge_id", Int), ("a", Int), ("b", Int)],
        key: &["edge_id"],
        alternate_keys: &[&["a", "b"]],
        foreign_keys: &[
            (&["a"], n::VERTEX, &["vertex_id"]),
            (&["b"], n::VERTEX, &["vertex_id"]),
        ],
    },
    Def {
        name: n::EDGE_END,
        attrs: &[("edge_id", Int), ("vertex_id", Int)],
        key: &["edge_id", "vertex_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["edge_id"], n::EDGE, &["edge_id"]),
            (&["vertex_id"], n::VERTEX, &["vertex_id"]),
        ],
    },
    Def {
        name: n::NEIGHBOR,
        attrs: &[("vertex_id", Int), ("neighbor_id", Int)],
        key: &["vertex_id", "neighbor_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["vertex_id"], n::VERTEX, &["vertex_id"]),
            (&["neighbor_id"], n::VERTEX, &["vertex_id"]),
        ],
    },
    Def {
        name: n::HARBOR_ANY,
        attrs: &[("vertex_id", Int)],
        key: &["vertex_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["vertex_id"], n::VERTEX, &["vertex_id"])],
    },
    Def {
        name: n::HARBOR_SPECIAL,
        attrs: &[("vertex_id", Int), ("resource", Text)],
        key: &["vertex_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["vertex_id"], n::VERTEX, &["vertex_id"]),
            (&["resource"], n::RESOURCE, &["resource"]),
        ],
    },
    Def {
        name: n::PLAYER,
        attrs: &[("player_id", Int), ("name", Text), ("kind", Text)],
        key: &["player_id"],
        alternate_keys: &[],
        foreign_keys: &[],
    },
    Def {
        name: n::HAND,
        attrs: &[("player_id", Int), ("resource", Text), ("amount", Int)],
        key: &["player_id", "resource"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["player_id"], n::PLAYER, &["player_id"]),
            (&["resource"], n::RESOURCE, &["resource"]),
        ],
    },
    Def {
        name: n::KNOWN,
        attrs: &[
            ("player_id", Int),
            ("resource", Text),
            ("low", Int),
            ("high", Int),
        ],
        key: &["player_id", "resource"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["player_id"], n::PLAYER, &["player_id"]),
            (&["resource"], n::RESOURCE, &["resource"]),
        ],
    },
    Def {
        name: n::BANK,
        attrs: &[("resource", Text), ("amount", Int)],
        key: &["resource"],
        alternate_keys: &[],
        foreign_keys: &[(&["resource"], n::RESOURCE, &["resource"])],
    },
    Def {
        name: n::BUILDING,
        attrs: &[("vertex_id", Int), ("player_id", Int), ("kind", Text)],
        key: &["vertex_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["vertex_id"], n::VERTEX, &["vertex_id"]),
            (&["player_id"], n::PLAYER, &["player_id"]),
        ],
    },
    Def {
        name: n::CAUSEWAY,
        attrs: &[("edge_id", Int), ("player_id", Int)],
        key: &["edge_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["edge_id"], n::EDGE, &["edge_id"]),
            (&["player_id"], n::PLAYER, &["player_id"]),
        ],
    },
    Def {
        name: n::STORM,
        attrs: &[("tile_id", Int)],
        key: &["tile_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["tile_id"], n::TILE, &["tile_id"])],
    },
    Def {
        name: n::CHARTER,
        attrs: &[("card_id", Int), ("kind", Text)],
        key: &["card_id"],
        alternate_keys: &[],
        foreign_keys: &[],
    },
    Def {
        name: n::DECK,
        attrs: &[("card_id", Int), ("position", Int)],
        key: &["card_id"],
        alternate_keys: &[&["position"]],
        foreign_keys: &[(&["card_id"], n::CHARTER, &["card_id"])],
    },
    Def {
        name: n::HELD,
        attrs: &[("card_id", Int), ("player_id", Int), ("bought_turn", Int)],
        key: &["card_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["card_id"], n::CHARTER, &["card_id"]),
            (&["player_id"], n::PLAYER, &["player_id"]),
        ],
    },
    Def {
        name: n::PLAYED,
        attrs: &[("card_id", Int), ("player_id", Int), ("played_turn", Int)],
        key: &["card_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["card_id"], n::CHARTER, &["card_id"]),
            (&["player_id"], n::PLAYER, &["player_id"]),
        ],
    },
    Def {
        name: n::AWARD,
        attrs: &[("award", Text), ("player_id", Int)],
        key: &["award"],
        alternate_keys: &[],
        foreign_keys: &[(&["player_id"], n::PLAYER, &["player_id"])],
    },
    Def {
        name: n::GAME,
        attrs: &[
            ("game_id", Int),
            ("phase", Text),
            ("turn", Int),
            ("current", Int),
            ("setup_step", Int),
            ("rolled", Bool),
            ("charter_played", Bool),
            ("free_causeways", Int),
            ("rng", Int),
            ("seed", Int),
            ("next_log", Int),
        ],
        key: &["game_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["current"], n::PLAYER, &["player_id"])],
    },
    Def {
        name: n::DICE,
        attrs: &[("game_id", Int), ("d1", Int), ("d2", Int)],
        key: &["game_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["game_id"], n::GAME, &["game_id"])],
    },
    Def {
        name: n::DISCARD_DUE,
        attrs: &[("player_id", Int), ("amount", Int)],
        key: &["player_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["player_id"], n::PLAYER, &["player_id"])],
    },
    Def {
        name: n::WINNER,
        attrs: &[("player_id", Int)],
        key: &["player_id"],
        alternate_keys: &[],
        foreign_keys: &[(&["player_id"], n::PLAYER, &["player_id"])],
    },
    Def {
        name: n::LOG,
        attrs: &[("seq", Int), ("turn", Int), ("text", Text)],
        key: &["seq"],
        alternate_keys: &[],
        foreign_keys: &[],
    },
    Def {
        name: n::OFFER,
        attrs: &[("game_id", Int), ("responder", Int)],
        key: &["game_id"],
        alternate_keys: &[],
        foreign_keys: &[
            (&["game_id"], n::GAME, &["game_id"]),
            (&["responder"], n::PLAYER, &["player_id"]),
        ],
    },
    Def {
        name: n::OFFER_LINE,
        attrs: &[
            ("game_id", Int),
            ("side", Text),
            ("resource", Text),
            ("amount", Int),
        ],
        key: &["game_id", "side", "resource"],
        alternate_keys: &[],
        // Lines exist only with an offer: a foreign key says so.
        foreign_keys: &[
            (&["game_id"], n::OFFER, &["game_id"]),
            (&["resource"], n::RESOURCE, &["resource"]),
        ],
    },
    Def {
        name: n::OFFERED,
        attrs: &[("offer_no", Int), ("responder", Int)],
        key: &["offer_no"],
        alternate_keys: &[],
        foreign_keys: &[(&["responder"], n::PLAYER, &["player_id"])],
    },
    Def {
        name: n::DECLINED,
        attrs: &[
            ("offer_no", Int),
            ("side", Text),
            ("resource", Text),
            ("amount", Int),
        ],
        key: &["offer_no", "side", "resource"],
        alternate_keys: &[],
        // Only an offer made this turn can have been declined.
        foreign_keys: &[
            (&["offer_no"], n::OFFERED, &["offer_no"]),
            (&["resource"], n::RESOURCE, &["resource"]),
        ],
    },
];

/// The relvars added with trade offers. A save written before them lacks
/// them; [`reconcile`] creates them, empty, when it is resumed.
const ADDED_WITH_TRADE_OFFERS: &[&str] = &[n::OFFER, n::OFFER_LINE, n::OFFERED];

/// The relvar added with public card knowledge (ADR 0007). A save written
/// before it lacks it; [`reconcile`] creates it and fills it from public
/// information only.
const ADDED_WITH_PUBLIC_KNOWLEDGE: &[&str] = &[n::KNOWN];

/// The relvar that records declined offers. A save written before it
/// lacks it; [`reconcile`] creates it empty, so a game resumed mid-turn
/// from such a save forgets the declines made before it was saved.
const ADDED_WITH_DECLINES: &[&str] = &[n::DECLINED];

/// Whether relvar `name` was added after the first version, so that an
/// older save may lack it.
fn added_later(name: &str) -> bool {
    [
        ADDED_WITH_TRADE_OFFERS,
        ADDED_WITH_PUBLIC_KNOWLEDGE,
        ADDED_WITH_DECLINES,
    ]
    .iter()
    .any(|names| names.contains(&name))
}

/// The two sides of an `OFFER_LINE`: what the proposer gives, and what the
/// proposer gets.
pub mod side {
    /// Cards the proposer would give the responder.
    pub const GIVE: &str = "give";
    /// Cards the proposer asks the responder for.
    pub const GET: &str = "get";
}

fn def(name: &str) -> Option<&'static Def> {
    DEFS.iter().find(|d| d.name == name)
}

/// The heading of relvar `name`: the empty heading (degree 0) for a name
/// that is not one of [`names`]. Every name the engine uses is one of them,
/// and a test checks that each has a non-empty heading.
#[must_use]
pub fn heading(name: &str) -> RelationType {
    let attrs: Vec<(&str, ScalarType)> = def(name)
        .map(|d| d.attrs.iter().map(|&(a, t)| (a, t.scalar())).collect())
        .unwrap_or_default();
    relation_type(&attrs)
}

/// Every relvar name, in creation order (referenced before referencing).
#[must_use]
pub fn relvar_names() -> Vec<&'static str> {
    DEFS.iter().map(|d| d.name).collect()
}

/// The relvars every save holds: all of them except those added after the
/// first version, which [`reconcile`] creates in an older save.
#[must_use]
pub fn required_relvar_names() -> Vec<&'static str> {
    DEFS.iter()
        .map(|d| d.name)
        .filter(|name| !added_later(name))
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn ge_zero(name: &str, attr: &str) -> CheckConstraint {
    CheckConstraint::new(
        name,
        format!("{attr} is never negative"),
        ConstraintExpression::Cmp {
            left: attr.to_string(),
            op: CmpOp::Ge,
            right: ValueOrRef::Value(ScalarValue::Int(0)),
        },
    )
}

fn gt_zero(name: &str, attr: &str) -> CheckConstraint {
    CheckConstraint::new(
        name,
        format!("{attr} is positive"),
        ConstraintExpression::Cmp {
            left: attr.to_string(),
            op: CmpOp::Gt,
            right: ValueOrRef::Value(ScalarValue::Int(0)),
        },
    )
}

fn one_of(name: &str, attr: &str, allowed: &[&str]) -> CheckConstraint {
    let eq = |v: &str| ConstraintExpression::Cmp {
        left: attr.to_string(),
        op: CmpOp::Eq,
        right: ValueOrRef::Value(ScalarValue::String(v.to_string())),
    };
    let expr = allowed.iter().skip(1).fold(eq(allowed[0]), |acc, v| {
        ConstraintExpression::Or(Box::new(acc), Box::new(eq(v)))
    });
    CheckConstraint::new(name, format!("{attr} is one of {allowed:?}"), expr)
}

fn between(name: &str, attr: &str, lo: i64, hi: i64) -> CheckConstraint {
    let cmp = |op, v| ConstraintExpression::Cmp {
        left: attr.to_string(),
        op,
        right: ValueOrRef::Value(ScalarValue::Int(v)),
    };
    CheckConstraint::new(
        name,
        format!("{attr} is between {lo} and {hi}"),
        ConstraintExpression::And(Box::new(cmp(CmpOp::Ge, lo)), Box::new(cmp(CmpOp::Le, hi))),
    )
}

/// `KNOWN`'s CHECKs: an interval never starts below zero or ends before
/// it starts.
fn knowledge_checks() -> CheckConstraints {
    CheckConstraints::new()
        .with_constraint(ge_zero("known_low_non_negative", "low"))
        .with_constraint(CheckConstraint::new(
            "known_low_within_high",
            "low is at most high",
            ConstraintExpression::Cmp {
                left: "low".to_string(),
                op: CmpOp::Le,
                right: ValueOrRef::Attribute("high".to_string()),
            },
        ))
}

fn checks() -> Vec<(&'static str, CheckConstraints)> {
    let resources: Vec<&str> = Resource::ALL.iter().map(|r| r.name()).collect();
    let charters: Vec<&str> = CharterKind::ALL.iter().map(|k| k.name()).collect();
    let terrains: Vec<&str> = Terrain::ALL.iter().map(|t| t.name()).collect();
    let awards: Vec<&str> = Award::ALL.iter().map(|a| a.name()).collect();
    let phases: Vec<&str> = Phase::ALL.iter().map(|p| p.name()).collect();
    [
        (
            n::RESOURCE,
            CheckConstraints::new().with_constraint(one_of(
                "known_resource",
                "resource",
                &resources,
            )),
        ),
        (
            n::HAND,
            CheckConstraints::new().with_constraint(ge_zero("hand_non_negative", "amount")),
        ),
        (n::KNOWN, knowledge_checks()),
        (
            n::BANK,
            CheckConstraints::new().with_constraint(ge_zero("bank_non_negative", "amount")),
        ),
        (
            n::BUILDING,
            CheckConstraints::new().with_constraint(one_of(
                "known_building",
                "kind",
                &[BuildingKind::Outpost.name(), BuildingKind::Citadel.name()],
            )),
        ),
        (
            n::PLAYER,
            CheckConstraints::new().with_constraint(one_of(
                "known_seat_kind",
                "kind",
                &["human", "bot"],
            )),
        ),
        (
            n::CHARTER,
            CheckConstraints::new().with_constraint(one_of("known_charter", "kind", &charters)),
        ),
        (
            n::TILE_TOKEN,
            CheckConstraints::new()
                .with_constraint(between("token_range", "token", 2, 12))
                .with_constraint(CheckConstraint::new(
                    "no_seven_token",
                    "7 is never a token",
                    ConstraintExpression::Cmp {
                        left: "token".to_string(),
                        op: CmpOp::Ne,
                        right: ValueOrRef::Value(ScalarValue::Int(7)),
                    },
                )),
        ),
        (
            n::DICE,
            CheckConstraints::new()
                .with_constraint(between("die_one", "d1", 1, 6))
                .with_constraint(between("die_two", "d2", 1, 6)),
        ),
        (
            n::DISCARD_DUE,
            CheckConstraints::new().with_constraint(ge_zero("discard_non_negative", "amount")),
        ),
        (
            n::TILE,
            CheckConstraints::new().with_constraint(one_of("known_terrain", "terrain", &terrains)),
        ),
        (
            n::AWARD,
            CheckConstraints::new().with_constraint(one_of("known_award", "award", &awards)),
        ),
        (
            n::GAME,
            CheckConstraints::new()
                .with_constraint(one_of("known_phase", "phase", &phases))
                .with_constraint(ge_zero("turn_non_negative", "turn"))
                .with_constraint(ge_zero("setup_step_non_negative", "setup_step"))
                .with_constraint(ge_zero("free_causeways_non_negative", "free_causeways")),
        ),
    ]
    .into_iter()
    .chain(offer_checks())
    .collect()
}

/// The CHECK constraints of the offer relvars.
fn offer_checks() -> [(&'static str, CheckConstraints); 3] {
    [
        (
            n::OFFER_LINE,
            CheckConstraints::new()
                .with_constraint(one_of("known_offer_side", "side", &[side::GIVE, side::GET]))
                .with_constraint(gt_zero("offer_amount_positive", "amount")),
        ),
        (
            n::DECLINED,
            CheckConstraints::new()
                .with_constraint(one_of(
                    "known_declined_side",
                    "side",
                    &[side::GIVE, side::GET],
                ))
                .with_constraint(gt_zero("declined_amount_positive", "amount")),
        ),
        (
            n::OFFERED,
            CheckConstraints::new().with_constraint(between(
                "offers_per_turn",
                "offer_no",
                1,
                i64::from(cost::OFFERS_PER_TURN),
            )),
        ),
    ]
}

/// Creates every relvar with its keys, foreign keys and CHECK constraints.
///
/// # Errors
///
/// Any error Relvar reports (for example, a relvar of the same name exists).
pub fn create<E: StorageEngine>(db: &mut Database<E>) -> Result<()> {
    create_relvars(db, &DEFS.iter().collect::<Vec<_>>())?;
    for (relvar, constraints) in checks() {
        db.set_check_constraints(relvar, constraints)?;
    }
    Ok(())
}

/// Creates the relvars `defs` with their keys, then their foreign keys
/// (once every target exists).
fn create_relvars<E: StorageEngine>(db: &mut Database<E>, defs: &[&Def]) -> Result<()> {
    for d in defs {
        db.create_relvar(d.name, heading(d.name))?;
        let mut keys =
            KeyConstraints::new().with_primary_key(PrimaryKey::new(strings(d.key)).alg()?);
        for alt in d.alternate_keys {
            keys = keys.with_candidate_key(CandidateKey::new(strings(alt)).alg()?);
        }
        db.set_key_constraints(d.name, keys)?;
    }
    for d in defs.iter().filter(|d| !d.foreign_keys.is_empty()) {
        let mut fks = ForeignKeyConstraints::new();
        for (from, target, to) in d.foreign_keys {
            fks = fks.with_foreign_key(
                ForeignKey::new(strings(from), (*target).to_string(), strings(to)).alg()?,
            );
        }
        db.set_foreign_key_constraints(d.name, fks)?;
    }
    Ok(())
}

fn count_by_player_exceeds(
    restrict: Option<ConstraintExpression>,
    relvar: &str,
    limit: u32,
) -> Query {
    let base = Query::scan(relvar);
    let base = match restrict {
        Some(expr) => base.restrict(expr),
        None => base,
    };
    base.summarize(vec!["player_id"], vec![Aggregation::count("pieces")])
        .restrict(ConstraintExpression::Cmp {
            left: "pieces".to_string(),
            op: CmpOp::Gt,
            right: ValueOrRef::Value(ScalarValue::Int(i64::from(limit))),
        })
}

fn kind_is(kind: BuildingKind) -> ConstraintExpression {
    ConstraintExpression::Cmp {
        left: "kind".to_string(),
        op: CmpOp::Eq,
        right: ValueOrRef::Value(ScalarValue::String(kind.name().to_string())),
    }
}

fn attr_is(attr: &str, op: CmpOp, value: ScalarValue) -> ConstraintExpression {
    ConstraintExpression::Cmp {
        left: attr.to_string(),
        op,
        right: ValueOrRef::Value(value),
    }
}

/// `GAME` restricted to the turn states in `phase` (or, with `CmpOp::Ne`,
/// outside it).
fn game_in(op: CmpOp, phase: Phase) -> Query {
    Query::scan(n::GAME).restrict(attr_is(
        "phase",
        op,
        ScalarValue::String(phase.name().to_string()),
    ))
}

fn rolled_is(rolled: bool) -> ConstraintExpression {
    attr_is("rolled", CmpOp::Eq, ScalarValue::Bool(rolled))
}

/// The assertions tying the turn state in `GAME` to the relvars that only
/// exist in some phases: `DICE`, `WINNER` and `DISCARD_DUE`.
fn turn_state_assertions() -> Vec<DeclarativeAssertion> {
    vec![
        DeclarativeAssertion::new(
            "dice_only_once_rolled",
            "The dice are on the table only after the turn's roll",
            AssertionCondition::IsEmpty(
                Query::scan(n::DICE).join(Query::scan(n::GAME).restrict(rolled_is(false))),
            ),
        ),
        DeclarativeAssertion::new(
            "rolled_turn_has_dice",
            "A turn that has rolled shows its dice",
            AssertionCondition::IsEmpty(
                Query::scan(n::GAME)
                    .restrict(rolled_is(true))
                    .not_matching(Query::scan(n::DICE)),
            ),
        ),
        DeclarativeAssertion::new(
            "roll_phase_not_rolled",
            "The roll phase waits for a roll that has not happened",
            AssertionCondition::IsEmpty(game_in(CmpOp::Eq, Phase::Roll).restrict(rolled_is(true))),
        ),
        DeclarativeAssertion::new(
            "winner_only_when_over",
            "A winner is named only once the game is over",
            AssertionCondition::IsEmpty(
                Query::scan(n::WINNER).join(game_in(CmpOp::Ne, Phase::Over)),
            ),
        ),
        DeclarativeAssertion::new(
            "over_has_a_winner",
            "A game that is over has a winner",
            AssertionCondition::IsEmpty(
                game_in(CmpOp::Eq, Phase::Over).not_matching(Query::scan(n::WINNER)),
            ),
        ),
        DeclarativeAssertion::new(
            "discards_only_in_discard_phase",
            "Discards are owed only in the discard phase",
            AssertionCondition::IsEmpty(
                Query::scan(n::DISCARD_DUE).join(game_in(CmpOp::Ne, Phase::Discard)),
            ),
        ),
        DeclarativeAssertion::new(
            "discard_phase_has_discards",
            "The discard phase waits on someone who owes a discard",
            AssertionCondition::IsEmpty(
                game_in(CmpOp::Eq, Phase::Discard).not_matching(Query::scan(n::DISCARD_DUE)),
            ),
        ),
        DeclarativeAssertion::new(
            "free_causeways_only_in_their_phase",
            "Free causeways are owed only in the free causeways phase",
            AssertionCondition::IsEmpty(
                game_in(CmpOp::Ne, Phase::FreeCauseways).restrict(attr_is(
                    "free_causeways",
                    CmpOp::Ne,
                    ScalarValue::Int(0),
                )),
            ),
        ),
    ]
}

/// `OFFER_LINE` restricted to one side, projected on `{game_id, resource}`.
fn offer_side(which: &str) -> Query {
    Query::scan(n::OFFER_LINE)
        .restrict(attr_is(
            "side",
            CmpOp::Eq,
            ScalarValue::String(which.to_string()),
        ))
        .project(vec!["game_id", "resource"])
}

/// `OFFERED` joined with `GAME`, restricted to offers made to the current
/// player.
fn offered_to_current() -> Query {
    Query::scan(n::OFFERED)
        .join(Query::scan(n::GAME))
        .restrict(ConstraintExpression::Cmp {
            left: "responder".to_string(),
            op: CmpOp::Eq,
            right: ValueOrRef::Attribute("current".to_string()),
        })
}

/// The `give` lines of the pending offer that ask for more of a resource
/// than the proposer (the current player) holds.
fn offer_beyond_the_proposers_hand() -> Query {
    Query::scan(n::OFFER_LINE)
        .restrict(attr_is(
            "side",
            CmpOp::Eq,
            ScalarValue::String(side::GIVE.to_string()),
        ))
        .project(vec!["game_id", "resource", "amount"])
        .rename(vec![("amount", "offered")])
        .join(Query::scan(n::GAME).project(vec!["game_id", "current"]))
        .join(Query::scan(n::HAND).rename(vec![("player_id", "current"), ("amount", "held")]))
        .restrict(ConstraintExpression::Cmp {
            left: "offered".to_string(),
            op: CmpOp::Gt,
            right: ValueOrRef::Attribute("held".to_string()),
        })
}

/// The assertions on trade offers: an offer is pending exactly in the
/// offer phase, has cards on both sides and no resource on both, gives no
/// more than the proposer holds, and is counted among the turn's offers,
/// which go to other players than the current one (so the pending offer
/// does too) and exist only once the turn has rolled (so ending the turn
/// clears them).
fn offer_assertions() -> Vec<DeclarativeAssertion> {
    let side_present = |name: &str, which: &str, text: &str| {
        DeclarativeAssertion::new(
            name,
            text,
            AssertionCondition::IsEmpty(
                Query::scan(n::OFFER).not_matching(offer_side(which).project(vec!["game_id"])),
            ),
        )
    };
    vec![
        DeclarativeAssertion::new(
            "offer_only_in_offer_phase",
            "A trade offer is pending only in the offer phase",
            AssertionCondition::IsEmpty(
                Query::scan(n::OFFER).join(game_in(CmpOp::Ne, Phase::Offer)),
            ),
        ),
        DeclarativeAssertion::new(
            "offer_phase_has_an_offer",
            "The offer phase waits on a pending offer",
            AssertionCondition::IsEmpty(
                game_in(CmpOp::Eq, Phase::Offer).not_matching(Query::scan(n::OFFER)),
            ),
        ),
        side_present(
            "offer_gives_something",
            side::GIVE,
            "A trade offer gives something",
        ),
        side_present(
            "offer_asks_something",
            side::GET,
            "A trade offer asks for something",
        ),
        DeclarativeAssertion::new(
            "offer_sides_disjoint",
            "No resource is on both sides of a trade offer",
            AssertionCondition::IsEmpty(offer_side(side::GIVE).join(offer_side(side::GET))),
        ),
        DeclarativeAssertion::new(
            "offer_within_the_proposers_hand",
            "The proposer holds every card a pending offer gives",
            AssertionCondition::IsEmpty(offer_beyond_the_proposers_hand()),
        ),
        DeclarativeAssertion::new(
            "offered_to_other_players",
            "The current player's offers went to other players",
            AssertionCondition::IsEmpty(offered_to_current()),
        ),
        DeclarativeAssertion::new(
            "offer_is_counted",
            "The pending offer is one of the turn's counted offers",
            AssertionCondition::IsEmpty(
                Query::scan(n::OFFER)
                    .project(vec!["responder"])
                    .minus(Query::scan(n::OFFERED).project(vec!["responder"])),
            ),
        ),
        DeclarativeAssertion::new(
            "offers_only_after_the_roll",
            "Offers are counted only in a turn that has rolled",
            AssertionCondition::IsEmpty(
                Query::scan(n::OFFERED).join(Query::scan(n::GAME).restrict(rolled_is(false))),
            ),
        ),
    ]
}

/// The assertions on public card knowledge: one interval per player and
/// resource, and every hand within its intervals.
fn knowledge_assertions() -> Vec<DeclarativeAssertion> {
    let attr_cmp = |left: &str, op, right: &str| ConstraintExpression::Cmp {
        left: left.to_string(),
        op,
        right: ValueOrRef::Attribute(right.to_string()),
    };
    vec![
        DeclarativeAssertion::new(
            KNOWLEDGE_COVERS_EVERY_HAND,
            "The table's knowledge has an interval for every player and resource",
            AssertionCondition::Equal(
                Query::scan(n::KNOWN).project(vec!["player_id", "resource"]),
                Query::scan(n::PLAYER)
                    .project(vec!["player_id"])
                    .join(Query::scan(n::RESOURCE)),
            ),
        ),
        DeclarativeAssertion::new(
            KNOWLEDGE_IS_SOUND,
            "Every hand lies within what the table knows about it",
            AssertionCondition::IsEmpty(Query::scan(n::HAND).join(Query::scan(n::KNOWN)).restrict(
                ConstraintExpression::Or(
                    Box::new(attr_cmp("amount", CmpOp::Lt, "low")),
                    Box::new(attr_cmp("amount", CmpOp::Gt, "high")),
                ),
            )),
        ),
    ]
}

/// Name of the assertion that the table's knowledge never contradicts a
/// hand: `IS_EMPTY((HAND JOIN KNOWN) WHERE amount < low OR amount > high)`.
pub const KNOWLEDGE_IS_SOUND: &str = "knowledge_is_sound";
/// Name of the assertion that `KNOWN` has one tuple per player and
/// resource: `KNOWN{player_id, resource} = PLAYER{player_id} JOIN RESOURCE`.
pub const KNOWLEDGE_COVERS_EVERY_HAND: &str = "knowledge_covers_every_hand";

fn card_ids(relvar: &str) -> Query {
    Query::scan(relvar).project(vec!["card_id"])
}

/// The declarative assertions: stored in Relvar's catalog, so a reopened
/// save enforces them with no re-registration.
#[must_use]
#[allow(clippy::too_many_lines)] // a list of independent assertions
pub fn declarative_assertions() -> Vec<DeclarativeAssertion> {
    let occupied = || Query::scan(n::BUILDING).project(vec!["vertex_id"]);
    vec![
        DeclarativeAssertion::new(
            "distance_rule",
            "No two buildings stand on neighbouring corners",
            AssertionCondition::IsEmpty(
                occupied()
                    .join(Query::scan(n::NEIGHBOR))
                    .join(occupied().rename(vec![("vertex_id", "neighbor_id")])),
            ),
        ),
        DeclarativeAssertion::new(
            "one_storm",
            "The storm is over exactly one hex",
            AssertionCondition::Cardinality {
                query: Query::scan(n::STORM),
                comparison: CmpOp::Eq,
                value: 1,
            },
        ),
        DeclarativeAssertion::new(
            "one_game",
            "There is exactly one turn state",
            AssertionCondition::Cardinality {
                query: Query::scan(n::GAME),
                comparison: CmpOp::Eq,
                value: 1,
            },
        ),
        DeclarativeAssertion::new(
            "one_winner",
            "At most one player wins",
            AssertionCondition::Cardinality {
                query: Query::scan(n::WINNER),
                comparison: CmpOp::Le,
                value: 1,
            },
        ),
        DeclarativeAssertion::new(
            "outpost_limit",
            "Nobody has more than 5 outposts on the board",
            AssertionCondition::IsEmpty(count_by_player_exceeds(
                Some(kind_is(BuildingKind::Outpost)),
                n::BUILDING,
                cost::OUTPOSTS_PER_PLAYER,
            )),
        ),
        DeclarativeAssertion::new(
            "citadel_limit",
            "Nobody has more than 4 citadels on the board",
            AssertionCondition::IsEmpty(count_by_player_exceeds(
                Some(kind_is(BuildingKind::Citadel)),
                n::BUILDING,
                cost::CITADELS_PER_PLAYER,
            )),
        ),
        DeclarativeAssertion::new(
            "causeway_limit",
            "Nobody has more than 15 causeways on the board",
            AssertionCondition::IsEmpty(count_by_player_exceeds(
                None,
                n::CAUSEWAY,
                cost::CAUSEWAYS_PER_PLAYER,
            )),
        ),
        DeclarativeAssertion::new(
            "every_charter_somewhere",
            "Every charter is in the deck, held or played",
            AssertionCondition::Equal(
                card_ids(n::DECK)
                    .union(card_ids(n::HELD))
                    .union(card_ids(n::PLAYED)),
                card_ids(n::CHARTER),
            ),
        ),
        DeclarativeAssertion::new(
            "deck_and_hands_disjoint",
            "No charter is both in the deck and held",
            AssertionCondition::IsEmpty(card_ids(n::DECK).intersect(card_ids(n::HELD))),
        ),
        DeclarativeAssertion::new(
            "deck_and_played_disjoint",
            "No charter is both in the deck and played",
            AssertionCondition::IsEmpty(card_ids(n::DECK).intersect(card_ids(n::PLAYED))),
        ),
        DeclarativeAssertion::new(
            "held_and_played_disjoint",
            "No charter is both held and played",
            AssertionCondition::IsEmpty(card_ids(n::HELD).intersect(card_ids(n::PLAYED))),
        ),
        DeclarativeAssertion::new(
            "hands_name_seated_players",
            "Every player has a hand row for every resource",
            AssertionCondition::Equal(
                Query::scan(n::HAND).project(vec!["player_id", "resource"]),
                Query::scan(n::PLAYER)
                    .project(vec!["player_id"])
                    .join(Query::scan(n::RESOURCE)),
            ),
        ),
    ]
    .into_iter()
    .chain(turn_state_assertions())
    .chain(offer_assertions())
    .chain(knowledge_assertions())
    .collect()
}

/// Name of the resource-conservation assertion.
pub const CONSERVATION: &str = "resources_conserved";
/// Name of the causeway-connectivity assertion.
pub const CONNECTIVITY: &str = "causeways_connected";

/// Every resource: bank plus all hands is the starting supply.
fn conserved<E: StorageEngine>(db: &Database<E>) -> Result<bool> {
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();
    for t in db.query(n::BANK)?.tuples() {
        *totals
            .entry(get_text(t, "resource")?.to_string())
            .or_default() += get_int(t, "amount")?;
    }
    for t in db.query(n::HAND)?.tuples() {
        *totals
            .entry(get_text(t, "resource")?.to_string())
            .or_default() += get_int(t, "amount")?;
    }
    Ok(totals.len() == Resource::ALL.len()
        && totals
            .values()
            .all(|&v| v == i64::from(cost::BANK_PER_RESOURCE)))
}

/// Every causeway is reachable along its owner's causeways from one of its
/// owner's buildings.
///
/// (A causeway may only be *built* from a corner nobody else holds, but an
/// opponent's later outpost on a corner of an existing network does not
/// disconnect it: it only breaks the network's length for the Grand
/// Causeway. So the invariant ignores who holds the corners.)
fn connected<E: StorageEngine>(db: &Database<E>) -> Result<bool> {
    let mut ends: BTreeMap<i64, (i64, i64)> = BTreeMap::new();
    for t in db.query(n::EDGE)?.tuples() {
        ends.insert(get_int(t, "edge_id")?, (get_int(t, "a")?, get_int(t, "b")?));
    }
    let mut owner_at: BTreeMap<i64, i64> = BTreeMap::new();
    for t in db.query(n::BUILDING)?.tuples() {
        owner_at.insert(get_int(t, "vertex_id")?, get_int(t, "player_id")?);
    }
    let mut roads: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for t in db.query(n::CAUSEWAY)?.tuples() {
        roads
            .entry(get_int(t, "player_id")?)
            .or_default()
            .push(get_int(t, "edge_id")?);
    }
    for (player, edges) in roads {
        let mut reached: BTreeSet<i64> = owner_at
            .iter()
            .filter(|&(_, &p)| p == player)
            .map(|(&v, _)| v)
            .collect();
        let mut remaining: Vec<(i64, i64)> =
            edges.iter().filter_map(|e| ends.get(e).copied()).collect();
        if remaining.len() != edges.len() {
            return Ok(false);
        }
        // Grow the network one causeway at a time.
        loop {
            let before = remaining.len();
            remaining.retain(|&(a, b)| {
                let joins = reached.contains(&a) || reached.contains(&b);
                if joins {
                    reached.insert(a);
                    reached.insert(b);
                }
                !joins
            });
            if remaining.is_empty() {
                break;
            }
            if remaining.len() == before {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The closure assertions: rules a query condition cannot express.
///
/// Relvar stores only their names: a reopened save must register them again
/// before it accepts any change (see [`reconcile`]).
#[must_use]
pub fn closure_assertions<E: StorageEngine>() -> Vec<DatabaseAssertion<E>> {
    vec![
        DatabaseAssertion::new(
            CONSERVATION,
            "Bank plus hands always hold 19 of each resource",
            |db: &mut Database<E>| conserved(db).unwrap_or(false),
        ),
        DatabaseAssertion::new(
            CONNECTIVITY,
            "Every causeway connects to its owner's network",
            |db: &mut Database<E>| connected(db).unwrap_or(false),
        ),
    ]
}

/// Installs every assertion on a freshly populated database.
///
/// # Errors
///
/// Any error Relvar reports, including a violation by the initial state.
pub fn install_assertions<E: StorageEngine>(db: &mut Database<E>) -> Result<()> {
    for a in declarative_assertions() {
        db.add_declarative_assertion(a)?;
    }
    for a in closure_assertions::<E>() {
        db.add_assertion(a)?;
    }
    Ok(())
}

/// Brings a reopened save's constraints up to this version's schema.
///
/// Registers the closure assertions the save names (Relvar stores only
/// their names), creates the relvars added since the save was written
/// (the offer relvars empty: a save from before trade offers has no offer
/// pending and has made none this turn; `KNOWN` filled from public
/// information only, see [`initial_knowledge`]), adds every assertion the
/// save's catalog lacks (a save written by an older version, or one
/// interrupted while it was created), and re-applies the CHECK constraints.
///
/// Every relvar of [`required_relvar_names`] must exist already.
///
/// # Errors
///
/// Any error Relvar reports, including a violation by the stored state.
pub fn reconcile<E: StorageEngine>(db: &mut Database<E>) -> Result<()> {
    // Relvar refuses every other change while a named closure assertion is
    // unregistered, so these come first.
    let unregistered = db.unregistered_assertions();
    for a in closure_assertions::<E>() {
        if unregistered.iter().any(|m| m == a.name()) {
            db.add_assertion(a)?;
        }
    }
    let missing: Vec<&Def> = DEFS
        .iter()
        .filter(|d| added_later(d.name) && !db.relvar_exists(d.name))
        .collect();
    create_relvars(db, &missing)?;
    // Every game has players, so an empty KNOWN was created (by this call,
    // or by one interrupted before it filled the relvar) and never filled.
    // An empty KNOWN never passes `knowledge_covers_every_hand`, so this
    // cannot overwrite real knowledge.
    if db.query(n::KNOWN)?.cardinality() == 0 {
        let hands = db.query(n::HAND)?;
        let known = initial_knowledge(&hands)?;
        db.multiple_assign([(n::KNOWN, relvar::Assignment::Replace(known))])?;
    }
    for (relvar, constraints) in checks() {
        db.set_check_constraints(relvar, constraints)?;
    }
    let declared: BTreeSet<String> = db
        .declarative_assertions()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    for a in declarative_assertions() {
        if !declared.contains(a.name()) {
            db.add_declarative_assertion(a)?;
        }
    }
    let registered: BTreeSet<String> = db
        .assertions()
        .iter()
        .map(|a| a.name().to_string())
        .collect();
    for a in closure_assertions::<E>() {
        if !registered.contains(a.name()) {
            db.add_assertion(a)?;
        }
    }
    Ok(())
}

/// What the table knows of every hand when it has seen none of the cards.
///
/// For each player in `hands` (a `HAND`-shaped relation): between none and
/// all of the hand's public card count of each resource, tightened by that
/// count ([`Knowledge::vague`]). Sound for any hands.
///
/// # Errors
///
/// [`crate::GameError::Corrupt`] if a tuple is malformed.
pub fn initial_knowledge(hands: &relvar::Relation) -> Result<relvar::Relation> {
    let mut totals: BTreeMap<i64, u32> = BTreeMap::new();
    for t in hands.tuples() {
        *totals.entry(get_int(t, "player_id")?).or_default() += get_count(t, "amount")?;
    }
    let known: BTreeMap<PlayerId, Knowledge> = totals
        .into_iter()
        .map(|(p, total)| (PlayerId(p), Knowledge::vague(total).tightened(total)))
        .collect();
    knowledge_relation(&known)
}

/// The `KNOWN` relation holding `known`.
///
/// # Errors
///
/// [`crate::GameError::Algebra`] if a tuple cannot be built.
pub fn knowledge_relation(known: &BTreeMap<PlayerId, Knowledge>) -> Result<relvar::Relation> {
    let mut tuples = Vec::new();
    for (p, k) in known {
        for r in Resource::ALL {
            tuples.push(row(&[
                int("player_id", p.0),
                text("resource", r.name()),
                int("low", i64::from(k.low[r])),
                int("high", i64::from(k.high[r])),
            ])?);
        }
    }
    relation(heading(n::KNOWN), tuples)
}

/// Reads one count per resource from a `{resource, amount}`-shaped relation.
///
/// # Errors
///
/// [`crate::GameError::Corrupt`] if a tuple names an unknown resource.
pub fn bundle_from(rel: &relvar::Relation) -> Result<crate::domain::Bundle> {
    let mut bundle = crate::domain::Bundle::EMPTY;
    for t in rel.tuples() {
        let name = get_text(t, "resource")?;
        let resource = Resource::parse(name)
            .filter(|r| r.name() == name)
            .ok_or_else(|| crate::GameError::Corrupt(format!("unknown resource {name}")))?;
        bundle[resource] += get_count(t, "amount")?;
    }
    Ok(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use relvar::InMemoryEngine;

    #[test]
    fn every_relvar_has_a_heading() {
        for name in relvar_names() {
            assert!(heading(name).heading().degree() > 0, "{name}");
        }
    }

    #[test]
    fn schema_creates_cleanly() {
        let mut db = Database::new(InMemoryEngine::new());
        create(&mut db).unwrap();
        assert_eq!(db.list_relvars().len(), DEFS.len());
    }

    #[test]
    fn relvars_added_later_are_the_only_optional_ones() {
        let required = required_relvar_names();
        assert_eq!(
            required.len()
                + ADDED_WITH_TRADE_OFFERS.len()
                + ADDED_WITH_PUBLIC_KNOWLEDGE.len()
                + ADDED_WITH_DECLINES.len(),
            DEFS.len()
        );
        for name in ADDED_WITH_TRADE_OFFERS
            .iter()
            .chain(ADDED_WITH_PUBLIC_KNOWLEDGE)
            .chain(ADDED_WITH_DECLINES)
        {
            assert!(!required.contains(name), "{name}");
            assert!(def(name).is_some(), "{name}");
        }
    }

    #[test]
    fn foreign_keys_reference_earlier_relvars() {
        // Creation order matters for readability, and every target exists.
        let names = relvar_names();
        for d in DEFS {
            for (_, target, _) in d.foreign_keys {
                assert!(names.contains(target), "{} -> {target}", d.name);
            }
        }
    }
}
