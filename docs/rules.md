# Tuple Isles — rules

Tuple Isles is a game for two to four players. You settle a small island of
hexes, collect the goods it produces, trade, and build until someone reaches
**10 points** on their own turn.

## The island

19 hexes form a hexagon. Each hex is one of six terrains:

| Terrain      | Hexes | Produces |
|--------------|------:|----------|
| Forest       | 4     | timber   |
| Clay pit     | 3     | clay     |
| Saltmarsh    | 4     | salt     |
| Fields       | 4     | grain    |
| Copper hills | 3     | copper   |
| Dunes        | 1     | nothing  |

Every hex except the dunes carries a number token from 2 to 12 (never 7). The
two most frequent numbers, 6 and 8, are never placed on neighbouring hexes. A
token's *pips* (how many of the 36 dice outcomes roll it) say how often the
hex produces: 6 and 8 have 5 pips, 2 and 12 have 1.

Pieces go on the **corners** (where up to three hexes meet; 54 in all) and the
**sides** (between two corners; 72 in all). Nine **harbors** sit on coastal
sides: four trade any resource at 3:1 and five trade one named resource at
2:1. A building on either corner of a harbor's side may use it.

The **storm** starts over the dunes. A hex under the storm produces nothing.

## Pieces and costs

| Piece    | Cost                         | Points | Limit per player |
|----------|------------------------------|-------:|-----------------:|
| Causeway | timber + clay                | —      | 15 |
| Outpost  | timber + clay + salt + grain | 1      | 5  |
| Citadel  | 2 grain + 3 copper (upgrades one of your outposts) | 2 | 4 |
| Charter  | salt + grain + copper        | (see below) | the deck holds 25 |

- A **causeway** must touch one of your buildings or one of your causeways.
  You cannot extend a causeway *through* a corner where another player has
  built.
- An **outpost** must stand on a corner touched by one of your causeways, and
  no building may stand on that corner or on any neighbouring corner (the
  *distance rule*).
- A **citadel** replaces one of your outposts, which goes back to your supply.

## Setup

Seats place in snake order: 1, 2, 3, 4, 4, 3, 2, 1. On each placement a seat
puts down a free outpost (distance rule applies, no causeway needed) and then
a free causeway touching *that* outpost. Your second outpost immediately
collects one card for each producing hex it touches.

## A turn

1. **Roll** two dice. (You may play one charter before rolling.)
2. **Production.** Every hex whose token matches the roll, and is not under
   the storm, pays each adjacent outpost one card of its resource and each
   adjacent citadel two. The bank holds 19 of each resource. If it cannot pay
   every claim on a resource, nobody collects that resource — unless only one
   player is owed, who then takes what is left.
3. **A seven** produces nothing. Instead:
   - every player holding more than 7 cards discards half of them (rounded
     down);
   - then you move the storm to a different hex and **raid** one random card
     from a player (not you) who has a building on that hex and holds at
     least one card. If anyone there holds cards, you must raid someone.
4. **Build, trade and play charters** in any order:
   - **Bank trade:** 4 of one resource for 1 of another; 3:1 with a generic
     harbor; 2:1 with that resource's harbor.
   - **Player trade:** offer another player a swap of cards; they accept
     or decline (see *Trading with players* below).
5. **End your turn.**

## Trading with players

On your turn, after rolling, you may **offer** another player a trade: some
of your cards for some of theirs, for example "1 clay and 1 salt for 2
grain". Every offer is made openly, at the table.

- Both sides must hold at least one card, and a resource cannot be on both
  sides.
- You must hold what you offer. Whether the other player can pay is not
  checked when you offer: only they know their hand.
- Play stops until the player you asked answers. They may **accept** (if
  they hold what you asked for), and the cards change hands; or
  **decline**, and nothing changes. Either way your turn goes on.
- You may make at most **3 offers** on one turn (to the same player or to
  different players, accepted or not). This keeps every game finite.

Only the player whose turn it is may offer; other players may only answer.

## What the table knows

Your hand is secret, but most of what happens to it is not: everyone sees
the cards you collect, pay, discard, trade and offer, and everyone always
knows how many cards you hold. From these alone the table can often tell
exactly what you hold, or at least a range for each resource ("between 1 and
3 clay"). A raid is seen, but not the card it takes, so after a raid the
table knows less about both players. When a decree takes a resource from
everyone, the table knows that nobody but its player holds any.

The game keeps this public knowledge for everyone (the `scores` view and
`query KNOWN` in the terminal game show it). The computer players choose
whom to offer a trade by it, and by nothing else: they never look at
another player's hand.

## Charters

Buy the top card of the charter deck. A charter cannot be played on the turn
it was bought, and you may play at most one charter per turn (before or
after rolling).

| Charter  | Copies | Effect |
|----------|-------:|--------|
| Warden   | 14 | Move the storm and raid, as on a seven. |
| Surveyor | 2  | Place two causeways for free. |
| Bounty   | 2  | Take any two resources from the bank. |
| Decree   | 2  | Name a resource: every other player gives you all of theirs. |
| Monument | 5  | Worth 1 hidden point; never played. |

## Awards

- **Grand Causeway** (2 points): the longest unbroken causeway of at least 5
  segments. A causeway is broken where another player has built on one of its
  corners: it may still start or end at such a corner, but it cannot pass
  through one. To take the award from its holder you must have a *strictly*
  longer causeway; a tie keeps it with the holder, even after the holder's
  causeway has been broken. If the holder no longer has a causeway of at
  least 5, or someone else's is strictly longer, the award goes to the single
  player with the longest qualifying causeway, or to nobody if that is tied
  or nobody qualifies.
- **Wardens' Banner** (2 points): the most wardens played, at least 3, with
  the same rules for ties.

## Winning

You win as soon as you have 10 points **during your own turn**. Points are:
1 per outpost, 2 per citadel, 2 per award, 1 per monument you hold.

---

Tuple Isles is an original game in the hex-island trading genre. Its rules
are written so that every one of them is either a relational constraint the
database enforces or a relational query over the game's relvars — see
[`schema.md`](schema.md).
