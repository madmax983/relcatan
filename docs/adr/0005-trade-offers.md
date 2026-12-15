# ADR 0005: Trades between players are offers stored in the game

- Status: accepted
- Date: 2026-12-15

## Context

Until now a trade between players was one move, `PlayerTrade`, that applied
at once: the engine assumed the other player's consent, and only the
terminal game asked for it, outside the game (a human was asked "Accept?",
a bot was consulted through `bot::accepts_trade`). Two things followed:

- the bot never proposed a trade, since nothing in the game could ask
  another seat for an answer;
- the question "is a trade waiting for an answer?" lived in the interface's
  call stack, not in the relvars, against ADR 0001 (a game saved while a
  human was being asked could not resume into that question).

## Decision

A trade is a small state machine, held entirely in relvars:

- `OfferTrade { with, give, get }` (current player, main phase) records the
  offer and moves the game to a new phase, `offer`. `Game::awaiting` then
  returns only the responder.
- The responder answers with `AcceptTrade` (both bundles change hands, as
  one statement through the ledger) or `DeclineTrade`. Either way the offer
  is withdrawn and play returns to the main phase. Offers and answers are
  public events, as at a real table.
- The pending offer is `OFFER {game_id, responder}` (key `{game_id}`, so at
  most one) and `OFFER_LINE {game_id, side, resource, amount}` with `side`
  `give` or `get`; the proposer is `GAME.current`. Absence is the empty
  relvar, never a NULL. A foreign key from `OFFER_LINE` to `OFFER` says that
  lines exist only with an offer; declarative assertions say that an offer
  exists exactly in the offer phase, gives and asks for something, never has
  a resource on both sides, and is counted.
- Each offer is also recorded in `OFFERED {offer_no, responder}` for the rest
  of the turn (cleared when the turn ends; an assertion ties it to a rolled
  turn). A CHECK keeps `offer_no` in 1..=3, so with the key there are at
  most three offers a turn, for every player. The bot uses the same relvar
  to remember whom it has asked.

The engine checks every rule first for a helpful error: the partner is
another seated player, both sides are non-empty and disjoint, the proposer
holds what they offer, and the turn has an offer left. It deliberately does
**not** check whether the responder can pay when the offer is made (that
would reveal their hand); `legal_actions` lists `AcceptTrade` for the
responder only when they can, and always `DeclineTrade`. `OfferTrade` itself
is never listed: its variety is unbounded, as `PlayerTrade`'s was.

The bot answers a pending offer with `accepts_trade`, and proposes offers
when it is a card or two short of a goal and holds cards that goal does not
need: one for one or two for one, only if the trade brings its goals closer
and the partner (judged by the same rule the bot answers with) would accept.

The count of offers is the cardinality of `OFFERED` rather than an attribute
of `GAME`: Relvar cannot change a relvar's heading, and `GAME` is referenced
by `DICE`'s and `OFFER`'s foreign keys and by many assertions, so a new
attribute would have made every older save unreadable. New relvars, by
contrast, are simply created by `schema::reconcile` when an older save is
resumed: empty, which is the right state for a save made before offers
existed.

## Consequences

- One way to trade with players. A game saved while an offer waits for an
  answer resumes into that question (tested in `tests/persistence.rs`).
- Bots trade with each other and with people. A bot chooses its partner
  from public information only (card count, and buildings that yield what
  it asks for and not what it offers), never from the partner's hand: an
  offer is public, so choosing by the hand would tell the table what that
  player holds. So bots guess, some offers are declined, and a bot makes at
  most one offer a turn. Over 20 bot-only games per table size (seeds
  3000..3020) they made 179 offers with 21 accepted (two seats), 302 with
  55 (three) and 482 with 105 (four).
- Every game stays finite: at most three offers per turn, enforced by the
  database, and the bot never asks the same player twice in a turn.
- Interfaces must handle a phase in which someone other than the current
  player moves (the terminal game hands a hotseat keyboard over to the
  responder, and back).
- The bot still reads every hand to choose a decree, as before, which is
  less fair but reveals no single hand. A pending
  offer may never give more than the proposer holds
  (`offer_within_the_proposers_hand`), so an accepted offer cannot fail on
  the proposer's side or show the responder the proposer's hand.
