# ADR 0007: What the table knows of each hand is kept in the game

- Status: accepted
- Date: 2026-12-15

## Context

A player's hand is secret, but most of what happens to it is public:
everyone sees the cards collected, paid, discarded, traded and offered, and
everyone knows how many cards each player holds. A careful player at a real
table tracks this, and often knows exactly what an opponent holds.

The game did not. The bot, choosing whom to offer a trade
([ADR 0005](0005-trade-offers.md)), could not read the partner's hand (an
offer is public, so choosing by the hand would leak it), and so guessed from
buildings and card counts: most of its offers were declined. It still read
every hand to choose a decree. Interfaces had nothing public to show about
other hands beyond their size.

## Decision

The public knowledge of every hand is a relvar,
`KNOWN {player_id, resource, low, high}` (key `{player_id, resource}`,
foreign keys to `PLAYER` and `RESOURCE`), maintained in the same transaction
as `HAND` by the same ledger. It is public: any player and any interface may
read it.

**An interval per resource.** The table's knowledge of one hand is a box:
for each resource, the player holds between `low` and `high`. The exact set
of hands the table could deduce is not a box (after a raid it knows "one
timber *or* one clay", a correlation), but a box is five pairs of numbers,
fits a relvar, is cheap to update, and each update can be proved sound.

```mermaid
flowchart LR
    E[public event] --> K["kernel update<br/>known_gain / known_loss /<br/>known_at_least / revealed /<br/>hidden_loss / hidden_gain"]
    K --> T["tighten by the<br/>public hand size"]
    T --> A["multiple_assign<br/>HAND + KNOWN + BANK"]
    A --> S{"knowledge_is_sound<br/>knowledge_covers_every_hand"}
```

| Public event | Update |
|--------------|--------|
| open gain of `k` (starting cards, production, bank trade, bounty, accepted offer) | both bounds `+ k` |
| open loss of `k` (building, charter, discard, bank trade, accepted offer, decree) | both bounds `- k` (saturating) |
| an offer giving `k` | `low := max(low, k)`: the proposer holds at least what they offer |
| a decree on `r` | every other player's `r` is revealed as exactly 0 |
| a raid | the victim's lows all drop by one, the raider's highs all rise by one |

After every update the bounds are narrowed with the hand's size (`tighten`):
`high[r] <= size - (sum of the other lows)` and
`low[r] >= size - (sum of the other highs)`.

**Why a raid widens.** The raided card's resource is seen only by the two
players involved. For the table it is any resource the victim might hold, so
every one of the victim's lows can drop by one and every one of the raider's
highs can rise by one. A box cannot say "exactly one of these", so the bounds
widen on every resource; `tighten` then wins back what the hand size proves
(a victim with one possible resource still has it known exactly). Refusals
leave everything unchanged: a move is one transaction.

**Proved.** Each update is a function in `kernel.rs` with a Verus proof in
`verify/verus/kernel.rs` that it is *sound*: if the real amount was within
the bounds before the event, it is within them after. `tighten` is proved
sound for every hand of the given size within the bounds, never looser than
its input, and consistent (`low <= high`) whenever such a hand exists. With
these the Verus run verifies 70 items (51 before). Proptest refinement tests
in `tests/kernel_refinement.rs` check the Rust functions against the same
specifications.

**Checked by the database.** A CHECK keeps `0 <= low <= high`
(`known_low_non_negative`, `known_low_within_high`); declarative assertions
say that every seated player has bounds for every resource
(`knowledge_covers_every_hand`) and that no hand lies outside them
(`knowledge_is_sound`). The proofs make the assertion hold by construction;
the assertion is the database refusing a move if the code ever disagreed.
The random-play and property tests also check soundness after every move.

**Older saves.** `schema::reconcile` creates `KNOWN` for a save that
predates it and fills it with what the hand sizes alone prove (each resource
between 0 and the size; an empty hand exactly), before adding the
assertions.

**The bot uses only public knowledge.** It no longer reads any other hand,
for trades or decrees:

- it asks a partner the table knows *surely* holds the card it wants, if
  there is one for any of its candidate trades; otherwise one who *may* hold
  it and produces it;
- it skips a partner who, given only what is known, would surely decline
  (judged by the same rule it answers offers with);
- it chooses a decree by the sum of the other players' known lows.

It still makes at most one offer a turn.

## Consequences

- Over 20 bot-only games per table size (seeds 3000..3020,
  `bot_trade_report`):

  | Seats | Offers (before) | Accepted (before) | Offers (after) | Accepted (after) | Turns (before -> after) |
  |------:|----------------:|------------------:|---------------:|-----------------:|------------------------:|
  | 2 | 179 | 21 | 325 | 129 | 1169 -> 1120 |
  | 3 | 302 | 55 | 441 | 263 | 1279 -> 1211 |
  | 4 | 482 | 105 | 596 | 404 | 1412 -> 1351 |

  Acceptance rose from 12-22% to 40-68%, and games got shorter. Knowledge
  stays sharp: summed over every move of three bot games (two to four
  seats), the table surely knew 9879 of the 11831 cards in hand (the sum of
  the lows; `bot_games_keep_the_tables_knowledge_sound_and_sharp`).
- This supersedes ADR 0005's note that the bot reads every hand to choose a
  decree: it reads none.
- Interfaces can show what is known of each hand (the terminal game's
  `scores` view and `query KNOWN`, the desktop window's offer picker), so a
  human sees what the bots see. `bot::TradeCounsel` lends the bot's
  partner judgement to a human proposer: the desktop window's trade
  assistant (ADR 0006) suggests offers with it.
- Every path that writes `HAND` must go through the ledger, which also
  writes `KNOWN`; a direct write is refused by `knowledge_is_sound` unless it
  writes `KNOWN` too (test helpers do).
- The box loses correlations (after a raid), and one pass of `tighten` is
  not proved to reach a fixed point. Both only make the knowledge less sharp,
  never wrong.
