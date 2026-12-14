//! A computer player. (Placeholder policy: the first legal move.)

use relvar::StorageEngine;

use crate::action::Action;
use crate::domain::PlayerId;
use crate::error::{GameError, Result};
use crate::game::Game;

/// Chooses a move for `p`.
///
/// # Errors
///
/// A database error, or [`GameError::IllegalMove`] if `p` has no move.
pub fn choose<E: StorageEngine>(game: &Game<E>, p: PlayerId) -> Result<Action> {
    let actions = game.legal_actions(p)?;
    actions
        .iter()
        .find(|a| !matches!(a, Action::EndTurn))
        .or_else(|| actions.first())
        .cloned()
        .ok_or_else(|| GameError::IllegalMove(format!("player {p} has no move")))
}
