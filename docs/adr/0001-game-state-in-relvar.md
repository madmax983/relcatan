# ADR 0001: The whole game state lives in Relvar

- Status: accepted
- Date: 2026-12-14

## Context

Tuple Isles exists to show what a relational database built on *The Third
Manifesto* (Relvar) can do in a real, stateful program. A game is a good test:
its rules are mostly invariants ("no two buildings on neighbouring corners",
"cards are neither created nor destroyed") and questions ("where may I
build?", "who collects on a 6?").

The usual design keeps the game in Rust structs and perhaps saves them to a
database. That would use Relvar as a file format and nothing more.

## Decision

Every fact about a game is a tuple in a relvar (see `docs/schema.md`). The
`Game` struct holds only the `Database`. In particular:

- the static island (hexes, corners, sides, harbors) is relvars, so placement
  rules are joins over them;
- the turn state, the dice and the random generator's state are relvars, so a
  saved game is complete and resumes exactly;
- rules that are invariants are **declared** as keys, foreign keys, CHECK
  constraints and database assertions, and Relvar checks them after every
  statement (the Golden Rule). The engine also checks each rule itself first,
  to give a helpful message; the database is the backstop;
- rules that are questions are **relational algebra** queries;
- every move is **one transaction**: a multiple assignment for the move, then
  follow-up statements for awards and victory, committed together or rolled
  back together.

## Consequences

- An engine bug that would corrupt a game (a duplicated card, a building next
  to another) fails loudly as an assertion violation instead.
- Persistence is free: with `relvar::PersistentEngine` every move is durable
  when it commits, and `Game::resume` continues the same game.
- Reading state costs a query per relvar per move (about 1.5 ms per move in
  release builds; a whole four-bot game of about 250 moves takes under half
  a second), fine for a turn-based game. Appending to `LOG` costs time
  linear in the log's size, because Relvar applies an insert by rewriting
  the whole relvar; a finished game's log is about 450 tuples, so this never
  shows. If it ever does, the fix belongs in Relvar (apply inserts as
  deltas), not in trimming the log.
- Relations are unordered sets. Anything shown to a player, or fed to the
  random generator, must be sorted explicitly or a resumed game diverges
  (a test caught exactly this).
- Closure assertions (Rust predicates) cannot be stored; Relvar stores their
  names and refuses changes to a reopened game until they are registered
  again. `Game::resume` and `Game::from_database` do this, and also add any
  constraint the save lacks (`schema::reconcile`), so an old or
  half-created save is held to the current schema.
