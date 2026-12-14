# Working on Tuple Isles

Tuple Isles is an original hex-island trading game whose entire state lives in
[Relvar](https://github.com/madmax983/relvar), a relational database built on
*The Third Manifesto*. Read [`docs/schema.md`](docs/schema.md) and the ADRs in
[`docs/adr/`](docs/adr/) before changing the engine.

## Layout

| Path | What |
|------|------|
| `crates/isles/src/domain.rs` | ids (newtypes), resources, terrains, pieces, costs |
| `crates/isles/src/kernel.rs` | pure arithmetic proved in `verify/verus/kernel.rs` |
| `crates/isles/src/board.rs` | island geometry and seeded layout |
| `crates/isles/src/schema.rs` | relvars, keys, foreign keys, CHECKs, assertions |
| `crates/isles/src/game.rs` | `Game`, creation/resume, reads, `Changes` + `commit` |
| `crates/isles/src/queries.rs` | the rules' questions as relational algebra |
| `crates/isles/src/rules.rs` | `apply`, `legal_actions`, `awaiting` |
| `crates/isles/src/bot.rs` | the computer player |
| `crates/isles-cli` | the `tuple-isles` terminal game |
| `verify/verus/` | Verus proofs of the kernel |
| `xtask/` | `cargo xtask ci`, `verus`, `coverage` |

## Rules of the code

- **All game state is in relvars.** Never cache state in Rust structs between
  moves. A new rule is either a constraint in `schema.rs` (if it is an
  invariant) or a query in `queries.rs` (if it is a question), and usually a
  check in `rules.rs` for a helpful error.
- **A move is one transaction** (`Game::apply`). Build changes with
  `Changes` and write them with `commit` as one `multiple_assign`. On any
  error the whole move rolls back; tests check that state is unchanged.
- **Relations are sets.** Sort anything shown to a player or fed to the RNG
  (`rel::ints` sorts). Keep identifying attributes in a projection before a
  `SUMMARIZE`, or equal claims collapse (see `queries::production`).
- **No NULLs.** Model absence as a missing tuple or a separate relvar.
- **Determinism.** The only randomness is the `Rng` stored in `GAME`. Bots
  must be deterministic.
- **`legal_actions` and `apply` agree.** Every listed action must apply; the
  random-play and property tests enforce this.
- **The kernel is proved.** Change a `kernel.rs` function only together with
  its proof in `verify/verus/kernel.rs` and the refinement test. Never add
  `assume`, `admit`, `external_body` or axioms.
- **Names.** Tuple Isles is an original game: use its own terms (outpost,
  citadel, causeway, charter, warden, storm, ...), never those of an existing
  commercial game.

## Checks before every commit

```bash
cargo fmt --all
```

```bash
cargo clippy --workspace --all-targets -- -D warnings
```

```bash
cargo test --workspace --release
```

or all three with `cargo xtask ci`. Proofs: `cargo xtask verus` (set `VERUS`
to a local `verus` binary to skip the download). Coverage target: 85% lines
(`cargo xtask coverage`).

Standards: clippy pedantic + nursery, no `unwrap()`/`expect()` outside tests,
doc comments on every public item, `thiserror` in the library and `anyhow` in
the binary, criterion benchmarks with `iter_batched` for engine hot paths.
