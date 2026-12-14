//! Errors.

use relvar::DatabaseError;

use crate::domain::{Bundle, PlayerId};

/// Everything that can go wrong in a game.
///
/// The first group are rule violations: the move asked for is not allowed,
/// and nothing changed. [`GameError::Database`] wraps an error from Relvar;
/// when it is an assertion violation it means a rule the engine should have
/// caught was caught by the database instead (the Golden Rule is the last
/// line of defence), and nothing changed either.
#[derive(Debug, thiserror::Error)]
pub enum GameError {
    /// Someone acted out of turn.
    #[error("it is not player {0}'s move")]
    NotYourMove(PlayerId),
    /// The action does not fit the current phase.
    #[error("{action} is not allowed now (phase: {phase})")]
    WrongPhase {
        /// The action attempted.
        action: String,
        /// The phase the game is in.
        phase: String,
    },
    /// A piece cannot go there.
    #[error("illegal placement: {0}")]
    IllegalPlacement(String),
    /// The player lacks the resources.
    #[error("not enough resources: need {need}, have {have}")]
    CannotAfford {
        /// What it costs.
        need: Bundle,
        /// What the player has.
        have: Bundle,
    },
    /// The player has used every piece of that kind.
    #[error("no {0} pieces left")]
    NoPiecesLeft(&'static str),
    /// The bank cannot supply what was asked.
    #[error("the bank cannot supply {0}")]
    BankShort(Bundle),
    /// Any other illegal move.
    #[error("{0}")]
    IllegalMove(String),
    /// The game has ended.
    #[error("the game is over")]
    GameOver,
    /// The new-game settings are unusable.
    #[error("bad configuration: {0}")]
    Config(String),
    /// Relvar refused a statement or a query failed.
    #[error("database: {0}")]
    Database(#[from] DatabaseError),
    /// A relational expression could not be evaluated.
    #[error("relational algebra: {0}")]
    Algebra(String),
    /// The stored state does not have the shape the engine wrote.
    #[error("stored game state is inconsistent: {0}")]
    Corrupt(String),
}

impl GameError {
    /// Whether this error is a rule violation by the player (as opposed to a
    /// fault in the engine or the database).
    #[must_use]
    pub const fn is_rule_violation(&self) -> bool {
        !matches!(
            self,
            Self::Database(_) | Self::Algebra(_) | Self::Corrupt(_) | Self::Config(_)
        )
    }
}

/// Result alias.
pub type Result<T, E = GameError> = core::result::Result<T, E>;

/// Converts the many error types of Relvar's algebra into [`GameError::Algebra`].
pub(crate) trait AlgebraExt<T> {
    /// Maps the error.
    fn alg(self) -> Result<T>;
}

impl<T, E: core::fmt::Display> AlgebraExt<T> for core::result::Result<T, E> {
    fn alg(self) -> Result<T> {
        self.map_err(|e| GameError::Algebra(e.to_string()))
    }
}
