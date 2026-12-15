# Tuple Isles

A hex-island trading and building game for two to four players, played in the
terminal, whose **entire state lives in [Relvar](https://github.com/madmax983/relvar)**,
a relational database built on C.J. Date and Hugh Darwen's *The Third Manifesto*.

Settle the island, collect timber, clay, salt, grain and copper when the dice
fall on your hexes, trade with the bank and your rivals, and race to 10 points
with outposts, citadels, charters and the island's two awards. Play against
built-in bots, with friends in hotseat, or watch the bots play each other.

Tuple Isles is an original game in the hex-island trading genre: see
[the rules](docs/rules.md).

## Play

You need a Rust toolchain (1.89 or newer).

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
cargo bench -p isles  # criterion benchmarks of the engine's hot paths
```

See [`CLAUDE.md`](CLAUDE.md) for the conventions the code follows.

## License

Apache-2.0. See [LICENSE](LICENSE).
