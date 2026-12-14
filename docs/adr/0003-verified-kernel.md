# ADR 0003: A small arithmetic kernel proved with Verus

- Status: accepted
- Date: 2026-12-14

## Context

Some rules are pure arithmetic with sharp edges: how many cards to discard,
which bank rate applies, how a short bank pays out, who holds an award after
a tie. Bugs there are easy to write and hard to notice in play.

## Decision

These functions live in `crates/isles/src/kernel.rs`, small and pure. Each is
restated with its specification in `verify/verus/kernel.rs` and proved with
Verus (pinned release, run by `cargo xtask verus`; `assume`, `admit`,
`external_body` and axioms are rejected before Verus runs). The properties
proved include: discards never exceed half a hand; bank rates are 2, 3 or 4
and never get worse with more harbors; an allotment never pays more than a
claim or more than the bank holds; a tie never passes an award; scores are
monotone; and transfers between hands and the bank conserve every resource.

`crates/isles/tests/kernel_refinement.rs` checks with property tests that the
Rust functions satisfy the same predicates, so the code and the proof cannot
drift apart silently.

## Consequences

- Changing a kernel function means changing its proof in the same commit.
- The relational layer (which relvars a move touches) is not proved; it is
  covered by Relvar's own Golden Rule enforcement plus scenario and property
  tests.
