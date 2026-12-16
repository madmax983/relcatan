# The Tuple Isles schema

Every fact about a game is a tuple in a Relvar relvar. There is no other game
state: the `Game` struct holds nothing but the database. The schema is
declared in [`crates/isles/src/schema.rs`](../crates/isles/src/schema.rs).

The design follows *The Third Manifesto*:

- **No NULLs.** The dunes have no number token, so `TILE_TOKEN` simply has no
  tuple for them. A 3:1 harbor names no resource, so generic and specific
  harbors are two relvars. Until the dice are rolled `DICE` is empty; until
  someone wins `WINNER` is empty; unless a trade offer waits for an answer
  `OFFER` and `OFFER_LINE` are empty.
- **No duplicates, no order.** Relations are sets. The charter deck's order is
  data (`DECK.position`), not storage order, and every list shown to a player
  is sorted explicitly.
- **No hidden ids.** Every identifier is a value with meaning: corner ids are
  positions on the island, card ids are cards.

## Relvars

```mermaid
erDiagram
    RESOURCE ||--o{ TERRAIN_YIELD : "yielded by"
    TILE ||--o| TILE_TOKEN : "numbered"
    TILE ||--o{ TILE_VERTEX : "has corner"
    VERTEX ||--o{ TILE_VERTEX : "on hex"
    VERTEX ||--o{ EDGE : "end a / b"
    EDGE ||--|{ EDGE_END : "ends"
    VERTEX ||--o{ NEIGHBOR : "next to"
    VERTEX ||--o| HARBOR_ANY : "3:1"
    VERTEX ||--o| HARBOR_SPECIAL : "2:1"
    RESOURCE ||--o{ HARBOR_SPECIAL : "trades"
    PLAYER ||--|{ HAND : "holds"
    RESOURCE ||--|{ HAND : "of"
    PLAYER ||--|{ KNOWN : "known of"
    RESOURCE ||--|{ KNOWN : "of"
    RESOURCE ||--|| BANK : "in bank"
    PLAYER ||--o{ BUILDING : "owns"
    VERTEX ||--o| BUILDING : "stands on"
    PLAYER ||--o{ CAUSEWAY : "owns"
    EDGE ||--o| CAUSEWAY : "runs along"
    TILE ||--|| STORM : "under"
    CHARTER ||--o| DECK : "undrawn"
    CHARTER ||--o| HELD : "held"
    CHARTER ||--o| PLAYED : "played"
    PLAYER ||--o{ HELD : "holds"
    PLAYER ||--o{ PLAYED : "played"
    PLAYER ||--o{ AWARD : "holds"
    PLAYER ||--o| DISCARD_DUE : "owes"
    PLAYER ||--o| WINNER : "won"
    PLAYER ||--|| GAME : "current"
    GAME ||--o| DICE : "rolled"
    GAME ||--o| OFFER : "pending"
    PLAYER ||--o| OFFER : "asked"
    OFFER ||--|{ OFFER_LINE : "gives / gets"
    RESOURCE ||--o{ OFFER_LINE : "of"
    PLAYER ||--o{ OFFERED : "asked this turn"
    OFFERED ||--o{ DECLINED : "declined"
    RESOURCE ||--o{ DECLINED : "of"
```

| Relvar | Heading | Key(s) | Holds |
|--------|---------|--------|-------|
| `RESOURCE` | resource | {resource} | the five resources |
| `TERRAIN_YIELD` | terrain, resource | {terrain}, {resource} | what each producing terrain yields |
| `TILE` | tile_id, q, r, terrain | {tile_id}, {q, r} | the hexes (axial coordinates) |
| `TILE_TOKEN` | tile_id, token | {tile_id} | number tokens |
| `VERTEX` | vertex_id, x, y | {vertex_id}, {x, y} | corners on the lattice |
| `TILE_VERTEX` | tile_id, vertex_id | {tile_id, vertex_id} | which corners each hex has |
| `EDGE` | edge_id, a, b | {edge_id}, {a, b} | sides |
| `EDGE_END` | edge_id, vertex_id | {edge_id, vertex_id} | each side's two ends |
| `NEIGHBOR` | vertex_id, neighbor_id | {vertex_id, neighbor_id} | corners one side apart |
| `HARBOR_ANY` | vertex_id | {vertex_id} | corners with a 3:1 harbor |
| `HARBOR_SPECIAL` | vertex_id, resource | {vertex_id} | corners with a 2:1 harbor |
| `PLAYER` | player_id, name, kind | {player_id} | seats |
| `HAND` | player_id, resource, amount | {player_id, resource} | cards in hand |
| `KNOWN` | player_id, resource, low, high | {player_id, resource} | what the whole table knows of each hand: the player holds between `low` and `high` of the resource (see *What the table knows* below) |
| `BANK` | resource, amount | {resource} | cards in the bank |
| `BUILDING` | vertex_id, player_id, kind | {vertex_id} | outposts and citadels |
| `CAUSEWAY` | edge_id, player_id | {edge_id} | causeways |
| `STORM` | tile_id | {tile_id} | where the storm is |
| `CHARTER` | card_id, kind | {card_id} | every charter card |
| `DECK` | card_id, position | {card_id}, {position} | undrawn charters |
| `HELD` | card_id, player_id, bought_turn | {card_id} | charters in hand |
| `PLAYED` | card_id, player_id, played_turn | {card_id} | charters played |
| `AWARD` | award, player_id | {award} | award holders |
| `GAME` | game_id, phase, turn, current, setup_step, rolled, charter_played, free_causeways, rng, seed, next_log | {game_id} | the turn state, including the random generator |
| `DICE` | game_id, d1, d2 | {game_id} | this turn's roll |
| `DISCARD_DUE` | player_id, amount | {player_id} | discards still owed after a 7 |
| `WINNER` | player_id | {player_id} | the winner |
| `LOG` | seq, turn, text | {seq} | the game log |
| `OFFER` | game_id, responder | {game_id} | the trade offer awaiting an answer, and whom it is made to |
| `OFFER_LINE` | game_id, side, resource, amount | {game_id, side, resource} | the pending offer's cards: `side` is `give` (the proposer gives) or `get` (the proposer asks for) |
| `OFFERED` | offer_no, responder | {offer_no} | the offers the current player has made this turn, numbered 1 to 3 |
| `DECLINED` | offer_no, side, resource, amount | {offer_no, side, resource} | the cards of each offer declined this turn (`give` or `get`), by its `OFFERED` number; cleared with `OFFERED` when the turn ends |

Every reference in the diagram is a foreign key, checked by Relvar. The
proposer of the pending offer is not stored: it is always `GAME.current`.
`OFFER_LINE`'s foreign key to `OFFER` is the rule "offer lines exist only
with an offer".

## Constraints

**CHECK constraints** (per tuple): hand, bank and discard amounts are never
negative; dice are 1 to 6; tokens are 2 to 12 and never 7; resources,
terrains, awards, phases (including `offer`) and building, seat and charter
kinds are known names; the turn number, setup step and free causeways left
are never negative; an offer line's side is `give` or `get` and its amount
is positive (`known_offer_side`, `offer_amount_positive`), and so is a
declined offer's (`known_declined_side`, `declined_amount_positive`); an offer number
is 1 to 3 (`offers_per_turn`: with `OFFERED`'s key, at most three offers a
turn); a known low is never negative and never above its high
(`known_low_non_negative`, `known_low_within_high`, the second comparing two
attributes of the tuple).

**Database assertions** (the Golden Rule, RM Prescription 23) are checked
after every statement, on the state the statement would produce. A violated
assertion rolls the statement back.

| Assertion | Kind | Rule |
|-----------|------|------|
| `distance_rule` | declarative | `IS_EMPTY(BUILDING{vertex_id} JOIN NEIGHBOR JOIN BUILDING{vertex_id AS neighbor_id})` |
| `one_storm` | declarative | `COUNT(STORM) = 1` |
| `one_game` | declarative | `COUNT(GAME) = 1` |
| `one_winner` | declarative | `COUNT(WINNER) <= 1` |
| `outpost_limit` | declarative | `IS_EMPTY((BUILDING WHERE kind = outpost) SUMMARIZE BY {player_id} ADD COUNT AS pieces WHERE pieces > 5)` |
| `citadel_limit` | declarative | likewise, 4 |
| `causeway_limit` | declarative | likewise on `CAUSEWAY`, 15 |
| `every_charter_somewhere` | declarative | `DECK{card_id} UNION HELD{card_id} UNION PLAYED{card_id} = CHARTER{card_id}` |
| `deck_and_hands_disjoint`, `deck_and_played_disjoint`, `held_and_played_disjoint` | declarative | pairwise `IS_EMPTY(A{card_id} INTERSECT B{card_id})` |
| `hands_name_seated_players` | declarative | `HAND{player_id, resource} = PLAYER{player_id} JOIN RESOURCE` |
| `knowledge_covers_every_hand` | declarative | `KNOWN{player_id, resource} = PLAYER{player_id} JOIN RESOURCE` |
| `knowledge_is_sound` | declarative | `IS_EMPTY((HAND JOIN KNOWN) WHERE amount < low OR amount > high)` |
| `dice_only_once_rolled` | declarative | `IS_EMPTY(DICE JOIN (GAME WHERE NOT rolled))` |
| `rolled_turn_has_dice` | declarative | `IS_EMPTY((GAME WHERE rolled) NOT MATCHING DICE)` |
| `roll_phase_not_rolled` | declarative | `IS_EMPTY(GAME WHERE phase = roll AND rolled)` |
| `winner_only_when_over`, `over_has_a_winner` | declarative | `IS_EMPTY(WINNER JOIN (GAME WHERE phase <> over))`, `IS_EMPTY((GAME WHERE phase = over) NOT MATCHING WINNER)` |
| `discards_only_in_discard_phase`, `discard_phase_has_discards` | declarative | likewise for `DISCARD_DUE` and the discard phase |
| `free_causeways_only_in_their_phase` | declarative | `IS_EMPTY(GAME WHERE phase <> free causeways AND free_causeways <> 0)` |
| `offer_only_in_offer_phase`, `offer_phase_has_an_offer` | declarative | `IS_EMPTY(OFFER JOIN (GAME WHERE phase <> offer))`, `IS_EMPTY((GAME WHERE phase = offer) NOT MATCHING OFFER)` |
| `offer_gives_something`, `offer_asks_something` | declarative | `IS_EMPTY(OFFER NOT MATCHING (OFFER_LINE WHERE side = give){game_id})`, likewise for `get` |
| `offer_sides_disjoint` | declarative | `IS_EMPTY((OFFER_LINE WHERE side = give){game_id, resource} JOIN (OFFER_LINE WHERE side = get){game_id, resource})` |
| `offer_within_the_proposers_hand` | declarative | `IS_EMPTY(((OFFER_LINE WHERE side = give){game_id, resource, amount} RENAME {amount AS offered} JOIN GAME{game_id, current} JOIN (HAND RENAME {player_id AS current, amount AS held})) WHERE offered > held)` |
| `offer_is_counted` | declarative | `IS_EMPTY(OFFER{responder} MINUS OFFERED{responder})` |
| `offered_to_other_players` | declarative | `IS_EMPTY((OFFERED JOIN GAME) WHERE responder = current)` (with `offer_is_counted`, the pending offer is made to another player too) |
| `offers_only_after_the_roll` | declarative | `IS_EMPTY(OFFERED JOIN (GAME WHERE NOT rolled))` (so ending the turn must clear them) |
| `resources_conserved` | closure | bank plus all hands hold 19 of each resource |
| `causeways_connected` | closure | every causeway reaches one of its owner's buildings along its owner's causeways |

Declarative assertions are stored in Relvar's catalog and come back with a
saved game. Closure assertions are Rust predicates; Relvar stores only their
names and refuses every change to a reopened game until they are registered
again. `Game::resume` calls `schema::reconcile`, which registers them,
creates the relvars added with trade offers (`OFFER`, `OFFER_LINE`,
`OFFERED`), with public card knowledge (`KNOWN`) and with recorded
declines (`DECLINED`) if the save predates them, fills `KNOWN` whenever it
is empty (also after a resume interrupted between creating and filling it), adds any assertion the save's catalog
lacks (a save from an older version, or one interrupted while it was being
created) and re-applies the CHECK constraints, so every save is held to the
current schema. The new relvars start empty, which is exactly right for an
older save: no offer can be pending and none has been made this turn
(`GAME`'s heading is unchanged, so no migration of its tuple is needed).
`KNOWN` is the one exception: it is filled before the assertions are added,
with what the table can be sure of from the hand sizes alone (each resource
between 0 and the hand's size, narrowed by the size; an empty hand is known
exactly), because an older save keeps no record of the public moves. A save
missing any other relvar, or its turn state, is refused as incomplete.

## What the table knows

`KNOWN` is the public half of `HAND`: per player and resource, an interval
`[low, high]` that the whole table could have deduced by watching every move
from the start ([ADR 0007](adr/0007-public-card-knowledge.md)). Every move
that writes `HAND` writes `KNOWN` in the same `multiple_assign`, through the
same ledger (`game::Ledger`), using the proved functions in
[`kernel.rs`](../crates/isles/src/kernel.rs):

| Public event | Bounds of the player concerned |
|--------------|--------------------------------|
| gains `k` cards openly (starting cards, production, bank trade, bounty, accepted offer) | `known_gain`: both bounds rise by `k` |
| gives `k` cards openly (building, charter, discard, bank trade, accepted offer, decree) | `known_loss`: both bounds drop by `k` |
| offers `k` cards in a trade | `known_at_least`: low becomes at least `k` |
| a decree takes all of a resource | `revealed(0)` for every other player |
| loses a raided card (resource unseen) | `hidden_loss`: every low drops by one |
| gains a raided card (resource unseen) | `hidden_gain`: every high rises by one |

After each update the bounds are narrowed with the hand's size, which is
public (`tighten`): no resource can exceed the size minus the other lows,
nor fall below the size minus the other highs. Each function is proved sound
in Verus, so `knowledge_is_sound` holds by construction; the assertion is
the database's own check that it does. Only the player knows their hand;
everyone may read `KNOWN`.

## Questions as queries

The rules ask questions of the state; each is a relational expression
([`queries.rs`](../crates/isles/src/queries.rs)).

**Where may an outpost go?**

```text
occupied := BUILDING{vertex_id}
near     := (occupied JOIN NEIGHBOR){neighbor_id} RENAME (neighbor_id AS vertex_id)
free     := VERTEX{vertex_id} MINUS occupied MINUS near
spots(p) := free INTERSECT ((CAUSEWAY WHERE player_id = p) JOIN EDGE_END){vertex_id}
```

**Who collects what when `n` is rolled?**

```text
(TILE_TOKEN WHERE token = n)
  NOT MATCHING STORM
  JOIN TILE{tile_id, terrain} JOIN TERRAIN_YIELD
  JOIN TILE_VERTEX JOIN BUILDING
  EXTEND amount := IF kind = 'citadel' THEN 2 ELSE 1
  {tile_id, vertex_id, player_id, resource, amount}
  SUMMARIZE BY {player_id, resource} ADD SUM(amount) AS total
```

The projection keeps `tile_id` and `vertex_id` on purpose: an outpost on two
forests is owed two timber, and without them the two claims would be equal
tuples and collapse into one.

**What is the pending offer?**

```text
OFFER JOIN GAME{game_id, current}          -- responder, and the proposer
(OFFER_LINE WHERE side = give){resource, amount}
(OFFER_LINE WHERE side = get){resource, amount}
```

**Who has played the most wardens?**

```text
PLAYED JOIN (CHARTER WHERE kind = 'warden')
  SUMMARIZE BY {player_id} ADD COUNT AS wardens
```

## A move is a transaction

```mermaid
sequenceDiagram
    participant UI as CLI / bot
    participant G as Game::apply
    participant DB as Relvar
    UI->>G: apply(player, action)
    G->>DB: begin
    G->>DB: read relvars, evaluate queries
    G->>G: check the rule, build the changes
    G->>DB: multiple_assign(HAND, KNOWN, BANK, BUILDING, GAME, LOG, ...)
    DB->>DB: keys, foreign keys, CHECKs, assertions on the final state
    G->>DB: follow-ups (awards, victory) as further statements
    alt every statement accepted
        G->>DB: commit
        G-->>UI: events
    else any rule or constraint fails
        G->>DB: rollback
        G-->>UI: error (state unchanged)
    end
```
