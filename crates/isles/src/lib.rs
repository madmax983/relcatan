//! # Tuple Isles
//!
//! A hex-island trading and building game for two to four players whose
//! entire state lives in [Relvar](https://github.com/madmax983/relvar), a
//! relational database built on *The Third Manifesto*.
//!
//! - [`board`] builds the island: 19 hexes, 54 corners, 72 sides, 9 harbors.
//! - [`schema`] declares the relvars, their keys and foreign keys, and the
//!   database assertions (the Golden Rule) that make illegal states fail.
//! - [`Game`] reads the state with relational algebra ([`queries`]) and plays
//!   each move as one transaction of relational assignments ([`rules`]).
//! - [`kernel`] holds the arithmetic whose properties are proved with Verus.
//! - [`Knowledge`] is what the whole table can deduce about each hand from
//!   public moves, kept in the `KNOWN` relvar.
//! - [`bot`] plays a seat.
//!
//! ```
//! use isles::{Action, Config, Game, Phase, Seat};
//!
//! let config = Config { seed: 7, seats: vec![Seat::human("Ada"), Seat::bot("Bot")] };
//! let mut game = Game::new_in_memory(&config).unwrap();
//! assert_eq!(game.turn_state().unwrap().phase, Phase::SetupOutpost);
//!
//! // Every corner is open at the start, so any legal move succeeds.
//! let first = game.legal_actions(isles::PlayerId(0)).unwrap()[0].clone();
//! game.apply(isles::PlayerId(0), &first).unwrap();
//! assert_eq!(game.turn_state().unwrap().phase, Phase::SetupCauseway);
//! ```

pub mod action;
pub mod board;
pub mod bot;
pub mod domain;
pub mod error;
pub mod game;
pub mod kernel;
pub mod knowledge;
pub mod queries;
pub mod rel;
pub mod rng;
pub mod rules;
pub mod schema;

pub use action::{Action, Event, Phase, Piece};
pub use domain::{
    Award, BuildingKind, Bundle, CardId, CharterKind, EdgeId, PlayerId, Resource, Terrain, TileId,
    VertexId, cost,
};
pub use error::{GameError, Result};
pub use game::{Config, Game, PlayerInfo, Seat, SeatKind, TurnState};
pub use knowledge::Knowledge;
pub use queries::{Offer, Score};
