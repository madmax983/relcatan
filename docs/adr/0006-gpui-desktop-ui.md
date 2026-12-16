# ADR 0006: A gpui desktop UI over the same engine

- Status: accepted
- Date: 2026-12-15

## Context

Tuple Isles was played only in the terminal, where the island is ASCII art
and every move is typed. Players asked for a window: a real hex island with
clickable corners, sides and hexes. The window must not weaken what the
terminal game guarantees: all state stays in Relvar, a move is one
transaction, hidden information stays hidden in hotseat play, and saved
games use the same directory rules.

## Decision

A new crate, `crates/isles-gui`, builds the `tuple-isles-gui` binary with
[gpui](https://www.gpui.rs/) 0.3 (`gpui_platform` with X11 and Wayland on
Linux, Metal on macOS, Direct3D 11 on Windows; on macOS with
`runtime_shaders`, so no Xcode is needed: see
[ADR 0008](0008-desktop-builds-and-macos.md)).

**gpui is a thin layer.** Everything that can be tested without a window
lives in plain modules:

| Module | What |
|--------|------|
| `geometry` | lattice to screen, fitting the island in the window, hit-testing a point to a corner, side or hex |
| `moves` | sorts `legal_actions` into the controls that offer them (board clicks, buttons, pickers) |
| `trade` | what the player at the keyboard may offer another player, and the offer being built (offers are the one move `legal_actions` never lists) |
| `assist` | the trade assistant: ideas for offers, what the table knows of each partner, what a draft would do (public information and the proposer's own hand only) |
| `table` | the controller: whose move it is, bot timing, hand-overs, what a viewer may see, commands and keys; produces a `Snapshot` per frame |
| `scene` | turns a `Snapshot` into coloured shapes (polygons, lines, circles, text) |
| `text`, `palette` | wording and colours |
| `launch` | the command line and opening a game |
| `view` | the only gpui module: paints the scene, lays out the panel, routes clicks and keys to `table` |

**The engine stays the referee.** The window never decides a rule:
highlights and buttons come from `legal_actions`, and every click or button
plays one `Action` through `Game::apply`. A refused move shows the engine's
error and changes nothing. Between moves the window keeps only presentation
state (the chosen build mode, half-made picks, the log it has shown, the
latest trade news); `Table::snapshot` rereads the game after each move. A
legal action with no dedicated control would be shown as a plain button
labelled with the action's own wording, so the window never hides a legal
move from a player.

**Trade offers.** `legal_actions` never lists `OfferTrade` (the variety of
offers is unbounded), so the offer picker cannot take its controls from it.
`trade::Trading` is read from the relvars instead (the proposer's hand, the
other players' public card counts and what the table knows of their hands
from `KNOWN`, the offers made this turn from `OFFERED`) and checks a draft
with the engine's rules: only held cards are given, no resource is on both
sides, no more cards are asked than the other player holds, at most 3
offers a turn. It also refuses an offer the partner surely cannot pay (the
table's upper bound for a resource asked is below the amount): the engine
would let it through, since only an acceptance needs the cards, but
everyone watching can tell it would fail. The draft's controls are disabled
with a reason rather than letting the engine refuse; whatever is sent still
goes through `Game::apply`, and an engine refusal is shown in the status
line with the draft kept. Answering uses the listed `AcceptTrade` and
`DeclineTrade`: Accept is enabled only when it is legal, that is when the
responder can pay, and only the responder (at the keyboard) is told why
not. While an offer is pending the game awaits only its responder, so the
existing hand-over rules pass the keyboard to a human responder and back to
the proposer. Offers and answers are public, as at a real table: they are
shown over the board as a toast (offered, accepted or declined, cleared at
the next turn), highlighted in the log, and named on the hand-over screen;
a game resumed with an offer pending shows it again.

**Trade assistant.** Bots decline most offers a player builds blind, so
the picker suggests offers and says what an offer would do. It uses only
information the whole table has, plus the proposer's own hand, never
another player's hand: an offer is public, so an assistant that chose by
hidden hands would tell the table what those hands hold.

- *Inputs.* `assist::Partner` carries a partner's public card count, what
  the table knows of their hand (`Game::knowledge`, ADR 0007), what their
  buildings yield (pips per 36 rolls), the offers made to them this turn
  (`OFFERED`) and the offers they declined this turn. It has no field for
  a hand. The proposer's goals are the builds open to them (a citadel with
  an outpost to upgrade, an outpost with a free corner, a charter while the
  deck lasts, a causeway with a side to build on), most valuable first.
- *Ideas.* For each goal one or two cards short, the candidates are the
  bot's: one lacking card for one spare card, then for two, then (two
  short) both lacking cards for two spare cards. A candidate must raise the
  proposer's goal progress (the bot's measure), so no idea robs a nearer
  goal for a farther one. Each goes to the best partner: never one who
  surely cannot pay, one who only may hold the card unless their buildings
  yield it, or one who declined this turn an offer at least as good for
  them; then partners who may welcome it, partners not asked yet, partners
  who surely hold it, those who do not produce what is given and those who
  produce most of what is asked. Whether a bot may welcome an offer comes
  from `isles::bot::TradeCounsel`, a small engine helper read from the
  proposer's seat that applies the bot's own answer rule to the cards the
  table knows the partner holds, as bots do when they choose partners.
  Ideas a partner may welcome come first, then by goal; the picker shows
  five, each labelled with its goal and reason ("for an outpost · Rook
  surely holds 1 grain"; "· they may well decline" when the counsel says
  no).
- *Controls.* Clicking an idea, or its digit while the picker is open
  (`Tab` for the next), fills the draft: partner and both sides. The
  digits choose build modes only while the picker is closed. An open picker
  moves to the top of the panel, with the draft, its preview and *Send*
  above the ideas, so the warnings and *Send* stay on the screen even in
  the smallest window.
- *Partners and preview.* Each partner is listed with their card count,
  what the table knows ("surely 2 grain, 1 clay; may hold timber, salt",
  "known card for card: 3 copper") and whether they were asked or declined
  this turn. Under the draft the preview says what it does for the
  proposer ("Then you can build an outpost.", "Brings a charter within 1
  card.", "Gives away the clay your causeway needs."), whether the partner
  surely, maybe or cannot pay, and that a bot would decline as far as the
  table can tell. *Cannot* disables *Send* with the reason.
- *Declines.* The engine records the cards of every offer declined this
  turn in `DECLINED` (keyed by its `OFFERED` number, cleared when the turn
  ends) and `Game::offers_declined` reads them, so a game saved and
  resumed mid-turn still knows them. The engine does not stop a proposer
  asking the same player again (bots never do; `OFFERED` only counts
  offers), so the assistant ranks players not yet asked first and never
  repeats a declined offer, or a worse one for the partner, to the same
  player.

**Shared with the terminal game.** `isles-cli` already parses the
arguments (`args`), creates saved games atomically and loads them (`app`),
names players in event text (`render::Cast`) and caps bot moves per turn
(`session`); the window reuses them, so the two programs accept the same
command lines, open each other's saves and word the log the same way.

**Hidden information as in the terminal.** With several humans, the board
is covered by a "Pass to NAME" screen until that player takes the keyboard;
only then is their hand shown. Other players' points are public points plus
a `+` while they may hold monuments. Private log lines (the charter you
bought, the card the storm took) are shown only to the players involved.
The seed, which fixes the deck and every roll, is shown only when no human
plays or the game is over.

**Bots** move one action at a time on a timer (`--delay`, 600 ms by
default), so a player can follow them; `watch` runs a bots-only game.

**Rust version.** gpui 0.3 does not build with the workspace's minimum
Rust (1.89): its dependencies need 1.90 to 1.95, and on 1.95 to 1.99
`gpui-macros` uses `str::trim_prefix`, which is unstable there. It builds
with 1.100. `isles-gui` therefore declares `rust-version = "1.100"`; the
MSRV job checks every other crate with 1.89
(`cargo check --workspace --exclude isles-gui`), and the stable jobs build
everything.

**CI.** On Linux, gpui links libxkbcommon and libxcb, and its platform
crates may use the Wayland, fontconfig and freetype libraries, so every
Linux job that builds the workspace (clippy, test, docs, coverage)
installs their development packages first. The test job runs on Linux,
macOS and Windows and ends by opening the real window on each
(`tuple-isles-gui --smoke`); the release workflow packages the game for
the three systems ([ADR 0008](0008-desktop-builds-and-macos.md)).

## Testing

- Unit tests for the trade assistant: candidates, partner choice (surely,
  maybe and producing, cannot), welcome ranking, declined offers, the
  progress rule, the knowledge and turn lines, and the preview. Table tests
  play ideas to bots by key and command until one is accepted and one
  declined (and is then not suggested again), refuse an offer the table
  knows cannot be paid, and check that two opponents with swapped hands
  but equal public knowledge give the same ideas (a hand-reading
  assistant fails it). Engine tests check that `TradeCounsel` answers as
  the bot does when a hand is known, never reads a hand, and yields what
  the dice produce.
- Unit tests and property tests for the pure modules (`proptest` checks
  that hit-testing round-trips every corner, side and hex at any window size
  and that every hit is a clickable spot near the point).
- Integration tests drive `Table` through whole games by clicks, buttons
  and keys, including hotseat hand-overs, discards, the storm's victim
  picker, charters, bank trades, building and sending trade offers (and
  the per-turn cap), answering offers from bots and, after a hand-over,
  from other humans, bots trading with each other, and resuming a saved
  game (with an offer pending).
- `scene` tests check what is drawn: terrain colours, tokens and their
  dots, harbors, the storm, highlights exactly on the clickable spots and
  pieces in their owners' colours.
- gpui view tests (`gpui` `test-support`, no display needed) open the
  view, click the painted board, press keys, advance the bot timer, send
  a trade offer to a bot, click a trade idea (its painted row) and send it,
  answer another human's offer after the hand-over and play a game to its
  end.

## Consequences

- Building the workspace on Linux needs the X11/Wayland development
  libraries, and running the window there needs a Vulkan driver. macOS
  needs only the Command Line Tools, and Windows the Visual Studio C++
  build tools with the Windows SDK that `rustup-init` installs (gpui
  compiles its Direct3D shaders with the SDK's `fxc.exe`); see
  [ADR 0008](0008-desktop-builds-and-macos.md).
- gpui is young and its API changes between releases; keeping it to
  `view.rs` limits what an upgrade touches.
- New actions appear in the window as generic buttons until they get a
  control of their own.
- The offer picker repeats the engine's offer rules to explain them early;
  if the rules change, `trade.rs` must follow (the engine still refuses
  whatever the picker lets through wrongly).
- The assistant's candidates and progress measure mirror the bot's
  (`bot.rs`); its welcome judgement is the bot's own through
  `TradeCounsel`. A change to the bot's goals should be followed in
  `assist.rs`. Its advice is only as sharp as the table's knowledge: after
  raids, a partner "may hold any resource" and ideas fall back on what
  their buildings yield.
