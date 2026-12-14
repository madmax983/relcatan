//! A computer player.
//!
//! Placeholder policy (to be replaced by the heuristic bot): the first legal
//! move that is not ending the turn.

use relvar::StorageEngine;

use crate::action::Action;
use crate::domain::{Bundle, PlayerId};
use crate::error::{GameError, Result};
use crate::game::Game;

/// Chooses a move for `p`, who must be one of [`Game::awaiting`]. The move is
/// always one of the moves [`Game::legal_actions`] lists, so applying it succeeds.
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

/// Whether bot `responder` accepts a trade offered by `proposer`, in which
/// `responder` would receive `receive` and hand over `pay`.
///
/// # Errors
///
/// A database error.
pub fn accepts_trade<E: StorageEngine>(
    game: &Game<E>,
    responder: PlayerId,
    proposer: PlayerId,
    receive: &Bundle,
    pay: &Bundle,
) -> Result<bool> {
    let _ = proposer;
    Ok(game.hand(responder)?.covers(pay) && receive.total() >= pay.total())
}
