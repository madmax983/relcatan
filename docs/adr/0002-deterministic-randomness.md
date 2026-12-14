# ADR 0002: Randomness is a stored, seeded generator

- Status: accepted
- Date: 2026-12-14

## Context

Dice, the island layout, the charter deck and raids are random. Tests need
reproducible games; saved games must resume with the same future; and a bug
report should be replayable from a seed.

## Decision

All randomness comes from one SplitMix64 generator (`kernel::splitmix64`,
wrapped by `rng::Rng`). Its 64-bit state is stored in the `GAME` relvar's
`rng` attribute and advanced inside the same statement as the move that
consumed it. The island and the deck are derived from the seed when the game
is created. No other source of randomness is used anywhere in the engine or
the bot.

## Consequences

- The same seed and the same sequence of moves always produce the same game,
  in memory or on disk, before or after a save (tested in
  `tests/persistence.rs`).
- Hidden information (the deck order, the next roll) is in the database. A
  player who reads the save files can predict the dice; Tuple Isles is a
  friendly game and accepts this.
