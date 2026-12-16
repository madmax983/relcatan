# Tuple Isles

A hex-island trading and building game for two to four players, played in the
terminal or in a desktop window, whose **entire state lives in [Relvar](https://github.com/madmax983/relvar)**,
a relational database built on C.J. Date and Hugh Darwen's *The Third Manifesto*.

Settle the island, collect timber, clay, salt, grain and copper when the dice
fall on your hexes, trade with the bank and your rivals, and race to 10 points
with outposts, citadels, charters and the island's two awards. Play against
built-in bots, with friends in hotseat, or watch the bots play each other.

Tuple Isles is an original game in the hex-island trading genre: see
[the rules](docs/rules.md).

## Play

You need a Rust toolchain (1.89 or newer), or a download: see
[Playing on macOS, Windows and Linux](#playing-on-macos-windows-and-linux).

```bash
cargo run --release -p isles-cli
```

That starts a game for one human ("You") against three bots on a random
island. Some variations:

```bash
cargo run --release -p isles-cli -- --seed 42 --players "Ada:human,Bo:human,Rook:bot"
```

```bash
cargo run --release -p isles-cli -- --save my-game
```

```bash
cargo run --release -p isles-cli -- load my-game
```

```bash
cargo run --release -p isles-cli -- watch --seed 7 --delay 200
```

- `--players` lists two to four seats in turn order; several humans play
  hotseat on one terminal.
- `--save DIR` keeps the game in a Relvar database in `DIR`. Every move is
  durable the moment it is made, and `load DIR` resumes it.
- `watch` lets the bots play a whole game.

At the prompt, `moves` lists every legal move with a number: type the
number, or the command itself (`build outpost 13`, `build causeway 51`,
`roll`, `trade clay for grain`, `offer Rook 1 clay for 1 salt`,
`play warden`, `end`, ...); `moves all` lists every move when there are
many. Players are named, never numbered (`offer Rook ...`,
`storm 7 Wren`). `board`, `hand` and `scores` show the state; `help` lists
everything. With several humans at one terminal, each hand-over waits for
Enter before showing the next player's hand; while a human plays, the seed
(which fixes the deck and every roll) is shown only when the game ends.
Because the game *is* a database, `relvars` and `query BUILDING` show you
the relvars behind the board (hiding what a player may not see: other
hands, the deck, the seed).

```text
                  0       1       2
                /   \  2:ti \   /   \
              3   #0  4   #1  5   #2  6
              | dunes |claypit| marsh |
        2:gr  |       |   11  |   5   |  3:1
              | STORM |   ••  |  •••• |
              7       8       9      10
            /   \   /   \   /   \   /   \
         11   #3 12   #4 13   #5 14   #6 15
          | marsh | hills | forest| forest|
          |   10  |   8   |   4   |   8   |
          |  •••  | ••••• |  •••  | ••••• |
         16      17      18      19      20
    3:1 /   \   /   \   /   \   /   \   /   \ 2:cl
```

Hexes show their id (`#5`), terrain, number token and its odds (dots);
corners and sides carry the ids you build on, and harbors sit on the coast.


## Desktop UI

`tuple-isles-gui` plays the same game in a window drawn with
[gpui](https://www.gpui.rs/). It needs Rust 1.100 or newer (the terminal
game still builds with 1.89):

```bash
cargo run --release -p isles-gui
```

It takes the same arguments as the terminal game, plus `--delay MS` (the
pause before each bot move; 600 by default, 400 when watching):

```bash
cargo run --release -p isles-gui -- --seed 42 --players "Ada:human,Bo:human,Rook:bot"
```

```bash
cargo run --release -p isles-gui -- --save my-game
```

```bash
cargo run --release -p isles-gui -- load my-game
```

```bash
cargo run --release -p isles-gui -- watch --seed 7 --delay 200
```

Games saved by either program can be loaded by the other.

**Controls.** The island shows terrain colours, number tokens (6 and 8 in
red, with dots for their odds), harbors with their rates and the storm.
Corners, sides and hexes you may click now are highlighted in yellow:
place your setup outposts and causeways, choose a build mode in the panel
(or press `1` causeway, `2` outpost, `3` citadel) and click where to build,
or click a hex to move the storm (and a name to choose whom it raids, or
`1`-`4`). The panel on the right holds your hand (resources, charters,
pieces left, your harbor rates), the scores (public points for rivals, `+`
when they may hold hidden monuments), the awards, the bank, the dice and
the log. Buttons and keys: `R` roll, `E` end the turn, `B` buy a charter,
`W` play a warden, `S` play a surveyor, Bounty... and Decree... open their
pickers, the bank row trades at your best rate, and when you must discard,
pick cards with `-`/`+`, or press `A` to pick for you and `Enter` to
discard. `Esc` cancels a half-made choice.

**Trading with players.** In your main phase, *Offer a trade...* (or `T`)
opens the offer picker at the top of the panel. Its *trade ideas* are
offers that finish (or bring nearer) a build you are one or two cards
short of, giving cards that build does not need: each names the partner
best placed to accept and why ("for an outpost · Rook surely holds 1
grain"), judged only from what the whole table knows of each hand, what
their buildings yield and the bots' own answer rule, never from anyone's
hidden cards. Click an idea, or press its number (`Tab` for the next), to
fill the offer; or choose whom to ask (each player's card count and what
the table knows of their hand are shown, and who was asked or declined
this turn), what you give (only cards you hold) and what you ask for with
`-`/`+` per resource. Under the offer, the picker says what it would do
for you ("Then you can build an outpost.", "Gives away the clay your
causeway needs.") and whether the partner surely, maybe or cannot pay;
an offer the table knows they cannot pay is not sent. *Send the offer*
(or `Enter`) sends it. You may make 3 offers a turn; after that the button
says so, and an offer declined this turn is not suggested again. An offer
made to you shows its terms with *Accept* (`Y`) and *Decline* (`N`); if you
cannot pay, only you are told so and you can only decline. With several
humans, the keyboard is handed to the player asked ("Pass to NAME" names
the offer) and back to the proposer after the answer. Every offer and
answer, bots' included, appears over the board and is highlighted in the
log, so a `watch` game shows the bots trading with each other.

With several humans, the window shows "Pass to NAME" between their turns
(and between an offer and its answer) and reveals a hand only when that
player clicks (or presses `Space`; not `Enter`, which also sends moves, so
pressing it twice never skips the hand-over); the seed is shown only when no human plays or the game is over. The game-over
screen shows the winner and the final scores with monuments revealed.

See [ADR 0006](docs/adr/0006-gpui-desktop-ui.md) for how the UI is built.

## Playing on macOS, Windows and Linux

The window and the terminal game run on macOS (12 or newer, Apple Silicon
and Intel), Windows and Linux. CI opens the window on all three on every
change (`tuple-isles-gui --smoke`).

### Download a build

Each [release](https://github.com/madmax983/relcatan/releases) has a
download per system; builds of the latest `main` are under the
[Release workflow](https://github.com/madmax983/relcatan/actions/workflows/release.yml)'s
runs, in *Artifacts* (GitHub zips each artifact once more; unzip it first).

| System | File | Holds |
|--------|------|-------|
| macOS | `tuple-isles-VERSION-macos-universal.zip` | `Tuple Isles.app` and the terminal game `tuple-isles` |
| Windows | `tuple-isles-VERSION-windows-x86_64.zip` | `tuple-isles-gui.exe` and `tuple-isles.exe` |
| Linux | `tuple-isles-VERSION-linux-x86_64.tar.gz` | `tuple-isles-gui` and `tuple-isles` |

**macOS: the first launch.** The app is signed ad hoc but not notarised
by Apple, so the first time macOS refuses to open it, warning that it
cannot check the app for malware. Either
right-click (or Control-click) `Tuple Isles.app`, choose **Open**, then
**Open** again (on macOS 15 and later: try to open it once, then System
Settings > Privacy & Security > **Open Anyway**), or clear the download
quarantine in Terminal, in the folder that holds the app:

```bash
xattr -dr com.apple.quarantine "Tuple Isles.app" tuple-isles
```

After that it opens with a double-click. To pass options to the window,
run its binary: `"Tuple Isles.app/Contents/MacOS/tuple-isles-gui" watch`.

**Windows.** The programs are not signed; if SmartScreen warns, choose
*More info*, then *Run anyway*. Double-click `tuple-isles-gui.exe` to play
in a window (it opens no console, and from a terminal it prints nothing,
`--help` included); run `tuple-isles.exe` in PowerShell or cmd for the
terminal game.

**Linux.** The build is made on Ubuntu 24.04 and may not start where glibc
is older than its 2.39. The window needs a Vulkan driver (`mesa-vulkan-drivers` on
Debian and Ubuntu) and an X11 or Wayland session. Without a display the
window refuses to start; play in the terminal instead.

Each download has a `FIRST-RUN.txt` with these steps.

### Build it yourself

Install Rust with [rustup](https://rustup.rs). The window needs Rust
1.100 or newer (`rustup update` if you installed it earlier); the terminal
game builds with 1.89.

- **macOS:** the Command Line Tools are enough (`xcode-select --install`
  if `cargo` asks for a linker); Xcode is not needed, because the window
  compiles its Metal shaders when it opens.
- **Windows:** the Visual Studio C++ build tools with the Windows SDK,
  which `rustup-init` offers to install (gpui compiles its Direct3D
  shaders with the SDK's `fxc.exe`).
- **Linux:** the X11 and Wayland development libraries:

  ```bash
  sudo apt-get install libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev libfontconfig-dev libfreetype-dev
  ```

  and a Vulkan driver to run the window (`mesa-vulkan-drivers` on Debian
  and Ubuntu).

Then, on every system:

```bash
cargo run --release -p isles-gui
```

To check that the window works (it opens, lets four bots play a few
moves and quits, with exit code 0 on success):

```bash
cargo run --release -p isles-gui -- --smoke
```

To build your own download (a signed `.app` in a `.zip` on macOS, add
`--universal` for Apple Silicon and Intel in one; a `.zip` on Windows; a
`.tar.gz` on Linux), written to `target/package/`:

```bash
cargo xtask package
```

See [ADR 0008](docs/adr/0008-desktop-builds-and-macos.md) for how the
builds are made.

## Why build a game on a relational database?

Because a board game is mostly **invariants** and **questions**, and those are
exactly what a relational database is for.

```mermaid
flowchart LR
    subgraph Relvar database
        S[(Island relvars<br/>TILE · VERTEX · EDGE · NEIGHBOR · HARBOR_*)]
        D[(Play relvars<br/>HAND · BANK · BUILDING · CAUSEWAY · STORM<br/>CHARTER · DECK · HELD · PLAYED · AWARD<br/>GAME · DICE · DISCARD_DUE · WINNER · LOG)]
        C{{Keys · foreign keys · CHECKs<br/>database assertions}}
    end
    UI[tuple-isles CLI] -->|apply move| G[Game::apply]
    BOT[bot] -->|choose move| G
    G -->|relational algebra queries| S
    G -->|relational algebra queries| D
    G -->|one transaction of<br/>multiple assignments| D
    C -.->|Golden Rule: checked on<br/>every statement| D
    K[kernel.rs] -.->|proved with Verus| V[verify/verus]
    G --> K
```

- **Invariants are constraints.** "No two buildings on neighbouring corners"
  is a database assertion:
  `IS_EMPTY(BUILDING{vertex_id} JOIN NEIGHBOR JOIN BUILDING{vertex_id AS neighbor_id})`.
  So are the piece limits, the single storm, the charter deck partition and
  conservation of resources. Relvar checks every one after every statement
  (TTM's Golden Rule); an engine bug that would corrupt a game rolls back
  instead.
- **Questions are queries.** Who collects on a 6? Where may an outpost go?
  Who has played the most wardens? Each is a few relational operators over
  the relvars ([`queries.rs`](crates/isles/src/queries.rs)).
- **A move is a transaction.** `Game::apply` writes each move as one
  multiple assignment plus follow-ups, committed or rolled back together.
- **Saving is free.** With Relvar's persistent engine every move is durable
  the moment it commits, and a saved game — random generator included —
  resumes exactly.
- **No NULLs, no duplicates, no order.** The dunes have no number token, so
  `TILE_TOKEN` has no tuple for them; the deck's order is a `position`
  attribute; everything shown to a player is sorted explicitly.

The full schema, constraint list and query catalogue are in
[`docs/schema.md`](docs/schema.md); the reasoning is in the
[architecture decision records](docs/adr/).

## Verified and tested

- **Proofs.** The rules' arithmetic (discards, bank rates, production when
  the bank runs short, award ties, scoring, resource conservation) is proved
  with [Verus](https://github.com/verus-lang/verus) in
  [`verify/verus/kernel.rs`](verify/verus/kernel.rs), and property tests
  check the Rust code satisfies the same specifications.
- **The database as a second referee.** Tests bypass the engine and write
  forbidden states straight into the relvars; Relvar refuses each one.
- **Scenario and property tests** cover every rule; random games check that
  every move the engine lists as legal is accepted and that the game never
  gets stuck; a save/resume test checks a reopened game continues exactly.

## Development

```bash
cargo xtask ci        # fmt check, clippy (pedantic + nursery), release tests
```

```bash
cargo xtask verus     # proofs (downloads the pinned Verus release)
```

```bash
cargo xtask coverage  # line coverage, must be >= 85%
```

```bash
cargo xtask package   # release archives for this system in target/package/
```

```bash
cargo bench -p isles  # criterion benchmarks of the engine's hot paths
```

See [`CLAUDE.md`](CLAUDE.md) for the conventions the code follows.

## License

Apache-2.0. See [LICENSE](LICENSE).
