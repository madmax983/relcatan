//! Tuple Isles in a desktop window, drawn with [gpui](https://www.gpui.rs).
//!
//! The window is a thin layer: everything it decides is in pure modules
//! tested without a window.
//!
//! - [`geometry`] places the island's corners, sides and hexes on screen
//!   and finds which one a click lands on.
//! - [`moves`] sorts the legal moves of the player at the keyboard into
//!   spots to click and buttons to press.
//! - [`trade`] checks a trade offer being built in the panel with the
//!   engine's rules (offers are the one move `legal_actions` never lists).
//! - [`assist`] is the trade assistant: ideas for offers, what the table
//!   knows of each partner and what a draft would do, from public
//!   information and the proposer's own hand only.
//! - [`table`] plays the game: whose move it is, who sits at the keyboard
//!   (hidden information as in the terminal game), bots, clicks, buttons,
//!   and a [`table::Snapshot`] of everything the window draws.
//! - [`scene`] turns a snapshot into shapes to paint; [`palette`] and
//!   [`text`] hold the colours and words.
//! - [`menu`] installs the application menu and the quit key.
//! - [`launch`] reads the command line (the terminal game's) and opens the
//!   game it names.
//! - [`view`] is the gpui view: it paints the scene, lays out the panel and
//!   moves the bots on a timer.

pub mod assist;
pub mod geometry;
pub mod launch;
pub mod menu;
pub mod moves;
pub mod palette;
pub mod scene;
pub mod table;
pub mod text;
pub mod trade;
pub mod view;
