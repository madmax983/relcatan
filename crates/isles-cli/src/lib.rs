//! The `tuple-isles` terminal game, as a library so its pieces can be tested.
//!
//! - [`args`] parses the command line.
//! - [`command`] parses what a player types at the prompt.
//! - [`render`] turns game state into text (the island map, hands, scores,
//!   relation tables).
//! - [`session`] is the game loop, generic over the storage engine and over
//!   its input and output.
//! - [`app`] wires them together for `new`, `load` and `watch`.

pub mod app;
pub mod args;
pub mod command;
pub mod render;
pub mod session;
