//! The rules: which moves are legal, and what each move does.
//!
//! [`Game::apply`] runs a move as one Relvar transaction. The move itself is
//! one multiple assignment; the follow-ups that depend on its result (award
//! changes, leaving the free-causeway phase, victory) are further statements
//! in the same transaction. Any error rolls the whole move back.

use std::collections::BTreeSet;

use relvar::StorageEngine;

use crate::action::{Action, Event, Phase, Piece};
use crate::domain::{
    Award, BuildingKind, Bundle, CharterKind, EdgeId, PlayerId, Resource, TileId, VertexId, cost,
};
use crate::error::{GameError, Result};
use crate::game::{Changes, Game, TurnState};
use crate::kernel;
use crate::rel::{int, relation, row, text};
use crate::schema::{heading, names as n, side};

impl<E: StorageEngine> Game<E> {
    /// Players who may move now: the current player; during a discard,
    /// everyone who still owes one; while a trade offer is pending, only the
    /// player it was made to. Empty once the game is over.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn awaiting(&self) -> Result<Vec<PlayerId>> {
        let state = self.turn_state()?;
        Ok(match state.phase {
            Phase::Over => Vec::new(),
            Phase::Discard => self.discards_due()?.into_keys().collect(),
            Phase::Offer => self.responder()?.into_iter().collect(),
            _ => vec![state.current],
        })
    }

    /// The player the pending offer was made to.
    fn responder(&self) -> Result<Option<PlayerId>> {
        Ok(self.offer()?.map(|o| o.responder))
    }

    /// Plays `action` for `actor`.
    ///
    /// Returns what happened. On error nothing changes.
    ///
    /// # Errors
    ///
    /// A rule violation ([`GameError::is_rule_violation`]) if the move is not
    /// allowed; otherwise a database fault.
    pub fn apply(&mut self, actor: PlayerId, action: &Action) -> Result<Vec<Event>> {
        self.db.begin()?;
        match self.apply_in_transaction(actor, action) {
            Ok(events) => {
                self.db.commit()?;
                Ok(events)
            }
            Err(e) => {
                self.db.rollback()?;
                Err(e)
            }
        }
    }

    fn apply_in_transaction(&mut self, actor: PlayerId, action: &Action) -> Result<Vec<Event>> {
        let state = self.turn_state()?;
        if state.phase == Phase::Over {
            return Err(GameError::GameOver);
        }
        let may_move = match state.phase {
            Phase::Discard => self.discards_due()?.contains_key(&actor),
            Phase::Offer => self.responder()? == Some(actor),
            _ => actor == state.current,
        };
        if !may_move {
            return Err(GameError::NotYourMove(actor));
        }

        let mut events = match (state.phase, action) {
            (Phase::SetupOutpost, Action::BuildOutpost(v)) => self.setup_outpost(state, *v)?,
            (Phase::SetupCauseway, Action::BuildCauseway(e)) => self.setup_causeway(state, *e)?,
            (Phase::Roll, Action::Roll) => self.roll(state)?,
            (
                Phase::Roll | Phase::Main,
                Action::PlayWarden
                | Action::PlaySurveyor
                | Action::PlayBounty(..)
                | Action::PlayDecree(_),
            ) => self.play_charter(state, action)?,
            (Phase::Discard, Action::Discard(b)) => self.discard(state, actor, b)?,
            (Phase::MoveStorm, Action::MoveStorm { tile, victim }) => {
                self.move_storm(state, *tile, *victim)?
            }
            (Phase::Main | Phase::FreeCauseways, Action::BuildCauseway(e)) => {
                self.build_causeway(state, *e)?
            }
            (Phase::Main, Action::BuildOutpost(v)) => self.build_outpost(state, *v)?,
            (Phase::Main, Action::BuildCitadel(v)) => self.build_citadel(state, *v)?,
            (Phase::Main, Action::BuyCharter) => self.buy_charter(state)?,
            (Phase::Main, Action::BankTrade { give, get }) => {
                self.bank_trade(state, *give, *get)?
            }
            (Phase::Main, Action::OfferTrade { with, give, get }) => {
                self.offer_trade(state, *with, give, get)?
            }
            (Phase::Offer, Action::AcceptTrade) => self.answer_offer(state, true)?,
            (Phase::Offer, Action::DeclineTrade) => self.answer_offer(state, false)?,
            (Phase::Main, Action::EndTurn) => self.end_turn(state)?,
            (phase, action) => {
                return Err(GameError::WrongPhase {
                    action: action.to_string(),
                    phase: phase.to_string(),
                });
            }
        };
        events.extend(self.settle()?);
        events.extend(self.refresh_awards()?);
        events.extend(self.check_victory()?);
        Ok(events)
    }

    // ---- setup -----------------------------------------------------------

    fn setup_outpost(&mut self, state: TurnState, v: VertexId) -> Result<Vec<Event>> {
        if !self.setup_outpost_spots()?.contains(&v) {
            return Err(GameError::IllegalPlacement(format!(
                "corner {v} is taken or next to a building"
            )));
        }
        let p = state.current;
        let players = self.players()?.len() as u32;
        let second_round = state.setup_step >= players;
        let mut ch = Changes::new(state);
        ch.insert(n::BUILDING, building_row(v, p, BuildingKind::Outpost)?)?;
        ch.event(Event::Built {
            player: p,
            kind: Piece::Building(BuildingKind::Outpost, v),
        });
        if second_round {
            let bundle = self.starting_bundle(v)?;
            let mut ledger = self.ledger()?;
            ledger.receive(p, &bundle)?;
            ch.ledger = Some(ledger);
            ch.event(Event::StartingResources { player: p, bundle });
        }
        ch.state.phase = Phase::SetupCauseway;
        self.commit(ch)
    }

    fn setup_causeway(&mut self, state: TurnState, e: EdgeId) -> Result<Vec<Event>> {
        let p = state.current;
        if !self.setup_causeway_spots(p)?.contains(&e) {
            return Err(GameError::IllegalPlacement(format!(
                "side {e} does not touch the outpost you just placed, or is taken"
            )));
        }
        let players = self.players()?.len() as u32;
        let mut ch = Changes::new(state);
        ch.insert(n::CAUSEWAY, causeway_row(e, p)?)?;
        ch.event(Event::Built {
            player: p,
            kind: Piece::Causeway(e),
        });
        ch.state.setup_step += 1;
        if ch.state.setup_step >= 2 * players {
            ch.state.phase = Phase::Roll;
            ch.state.turn = 1;
            ch.state.current = PlayerId(0);
            ch.event(Event::TurnBegan {
                player: PlayerId(0),
                turn: 1,
            });
        } else {
            ch.state.phase = Phase::SetupOutpost;
            ch.state.current =
                PlayerId(i64::from(kernel::setup_seat(players, ch.state.setup_step)));
        }
        self.commit(ch)
    }

    // ---- the dice ----------------------------------------------------------

    fn roll(&mut self, state: TurnState) -> Result<Vec<Event>> {
        let p = state.current;
        let mut ch = Changes::new(state);
        let d1 = ch.state.rng.die();
        let d2 = ch.state.rng.die();
        ch.state.rolled = true;
        ch.replace(
            n::DICE,
            relation(
                heading(n::DICE),
                [row(&[
                    int("game_id", 1),
                    int("d1", i64::from(d1)),
                    int("d2", i64::from(d2)),
                ])?],
            )?,
        );
        ch.event(Event::Rolled { player: p, d1, d2 });
        let sum = d1 + d2;
        if sum == 7 {
            let ledger = self.ledger()?;
            let due: Vec<(PlayerId, u32)> = ledger
                .hands
                .iter()
                .map(|(&q, hand)| (q, kernel::discard_count(hand.total())))
                .filter(|&(_, k)| k > 0)
                .collect();
            if due.is_empty() {
                ch.state.phase = Phase::MoveStorm;
            } else {
                for &(q, k) in &due {
                    ch.insert(
                        n::DISCARD_DUE,
                        row(&[int("player_id", q.0), int("amount", i64::from(k))])?,
                    )?;
                }
                ch.state.phase = Phase::Discard;
                ch.event(Event::MustDiscard(due));
            }
        } else {
            let claims = self.production(sum)?;
            let mut ledger = self.ledger()?;
            let claimants: Vec<PlayerId> = claims.keys().copied().collect();
            let mut paid: Vec<Bundle> = vec![Bundle::EMPTY; claimants.len()];
            for r in Resource::ALL {
                let demands: Vec<u32> = claimants.iter().map(|q| claims[q][r]).collect();
                let grant = kernel::allot(&demands, ledger.bank[r]);
                if demands.iter().any(|&d| d > 0) && grant.iter().all(|&g| g == 0) {
                    ch.event(Event::Shortage(r));
                }
                for (i, g) in grant.into_iter().enumerate() {
                    paid[i][r] = g;
                }
            }
            for (q, bundle) in claimants.into_iter().zip(paid) {
                if !bundle.is_empty() {
                    ledger.receive(q, &bundle)?;
                    ch.event(Event::Produced { player: q, bundle });
                }
            }
            ch.ledger = Some(ledger);
            ch.state.phase = Phase::Main;
        }
        self.commit(ch)
    }

    fn discard(&mut self, state: TurnState, actor: PlayerId, b: &Bundle) -> Result<Vec<Event>> {
        let due = self.discards_due()?;
        let owed = due.get(&actor).copied().unwrap_or(0);
        if b.total() != owed {
            return Err(GameError::IllegalMove(format!(
                "you must discard exactly {owed} cards, not {}",
                b.total()
            )));
        }
        let mut ledger = self.ledger()?;
        ledger.pay(actor, b)?;
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.delete(
            n::DISCARD_DUE,
            row(&[int("player_id", actor.0), int("amount", i64::from(owed))])?,
        )?;
        ch.event(Event::Discarded {
            player: actor,
            bundle: *b,
        });
        if due.len() == 1 {
            ch.state.phase = Phase::MoveStorm;
        }
        self.commit(ch)
    }

    /// Players at `tile` (other than `p`) who hold at least one card.
    fn raid_targets(&self, tile: TileId, p: PlayerId) -> Result<BTreeSet<PlayerId>> {
        let ledger = self.ledger()?;
        Ok(self
            .players_at(tile, p)?
            .into_iter()
            .filter(|q| ledger.hand(*q).total() > 0)
            .collect())
    }

    fn move_storm(
        &mut self,
        state: TurnState,
        tile: TileId,
        victim: Option<PlayerId>,
    ) -> Result<Vec<Event>> {
        let p = state.current;
        let tiles = self.rel(n::TILE)?;
        if !tiles
            .tuples()
            .any(|t| t.get_typed::<i64>("tile_id") == Some(tile.0))
        {
            return Err(GameError::IllegalPlacement(format!(
                "there is no hex {tile}"
            )));
        }
        if tile == self.storm()? {
            return Err(GameError::IllegalPlacement(
                "the storm must move to a different hex".to_string(),
            ));
        }
        let targets = self.raid_targets(tile, p)?;
        let mut ch = Changes::new(state);
        ch.replace(
            n::STORM,
            relation(heading(n::STORM), [row(&[int("tile_id", tile.0)])?])?,
        );
        ch.event(Event::StormMoved(tile));
        match victim {
            None if targets.is_empty() => {}
            None => {
                return Err(GameError::IllegalMove(
                    "choose a player to raid: someone at that hex holds cards".to_string(),
                ));
            }
            Some(v) if !targets.contains(&v) => {
                return Err(GameError::IllegalMove(format!(
                    "player {v} has no building with cards at hex {tile}"
                )));
            }
            Some(v) => {
                let mut ledger = self.ledger()?;
                let hand = ledger.hand(v);
                let pick = ch.state.rng.below(u64::from(hand.total())) as u32;
                let resource = nth_card(&hand, pick)
                    .ok_or_else(|| GameError::Corrupt("raid picked a missing card".to_string()))?;
                // The table sees a card change hands, not which one.
                ledger.raid(v, p, resource)?;
                ch.ledger = Some(ledger);
                ch.event(Event::Raided {
                    thief: p,
                    victim: v,
                    resource,
                });
            }
        }
        ch.state.phase = after_interlude(&ch.state);
        self.commit(ch)
    }

    // ---- building ------------------------------------------------------------

    fn build_causeway(&mut self, state: TurnState, e: EdgeId) -> Result<Vec<Event>> {
        let p = state.current;
        let free = state.phase == Phase::FreeCauseways;
        if self.piece_counts(p)?.2 >= cost::CAUSEWAYS_PER_PLAYER {
            return Err(GameError::NoPiecesLeft("causeway"));
        }
        if !self.causeway_spots(p)?.contains(&e) {
            return Err(GameError::IllegalPlacement(format!(
                "side {e} is taken or not connected to your network"
            )));
        }
        let mut ch = Changes::new(state);
        if free {
            ch.state.free_causeways = ch.state.free_causeways.saturating_sub(1);
        } else {
            let mut ledger = self.ledger()?;
            ledger.pay(p, &cost::CAUSEWAY)?;
            ch.ledger = Some(ledger);
        }
        ch.insert(n::CAUSEWAY, causeway_row(e, p)?)?;
        ch.event(Event::Built {
            player: p,
            kind: Piece::Causeway(e),
        });
        self.commit(ch)
    }

    fn build_outpost(&mut self, state: TurnState, v: VertexId) -> Result<Vec<Event>> {
        let p = state.current;
        if self.piece_counts(p)?.0 >= cost::OUTPOSTS_PER_PLAYER {
            return Err(GameError::NoPiecesLeft("outpost"));
        }
        if !self.outpost_spots(p)?.contains(&v) {
            return Err(GameError::IllegalPlacement(format!(
                "corner {v} is taken, next to a building, or not on your causeways"
            )));
        }
        let mut ledger = self.ledger()?;
        ledger.pay(p, &cost::OUTPOST)?;
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.insert(n::BUILDING, building_row(v, p, BuildingKind::Outpost)?)?;
        ch.event(Event::Built {
            player: p,
            kind: Piece::Building(BuildingKind::Outpost, v),
        });
        self.commit(ch)
    }

    fn build_citadel(&mut self, state: TurnState, v: VertexId) -> Result<Vec<Event>> {
        let p = state.current;
        if !self.buildings_of(p, BuildingKind::Outpost)?.contains(&v) {
            return Err(GameError::IllegalPlacement(format!(
                "you have no outpost at corner {v}"
            )));
        }
        if self.piece_counts(p)?.1 >= cost::CITADELS_PER_PLAYER {
            return Err(GameError::NoPiecesLeft("citadel"));
        }
        let mut ledger = self.ledger()?;
        ledger.pay(p, &cost::CITADEL)?;
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.delete(n::BUILDING, building_row(v, p, BuildingKind::Outpost)?)?;
        ch.insert(n::BUILDING, building_row(v, p, BuildingKind::Citadel)?)?;
        ch.event(Event::Built {
            player: p,
            kind: Piece::Building(BuildingKind::Citadel, v),
        });
        self.commit(ch)
    }

    /// `(outposts, citadels, causeways)` on the board for `p`.
    pub(crate) fn piece_counts(&self, p: PlayerId) -> Result<(u32, u32, u32)> {
        let outposts = self.buildings_of(p, BuildingKind::Outpost)?.len() as u32;
        let citadels = self.buildings_of(p, BuildingKind::Citadel)?.len() as u32;
        let causeways = self
            .rel(n::CAUSEWAY)?
            .restrict(|t| t.get_typed::<i64>("player_id") == Some(p.0))
            .cardinality() as u32;
        Ok((outposts, citadels, causeways))
    }

    // ---- charters --------------------------------------------------------------

    fn buy_charter(&mut self, state: TurnState) -> Result<Vec<Event>> {
        let p = state.current;
        let (card, position) = self
            .top_of_deck()?
            .ok_or_else(|| GameError::IllegalMove("the charter deck is empty".to_string()))?;
        let mut ledger = self.ledger()?;
        ledger.pay(p, &cost::CHARTER)?;
        let kind = self
            .charter_kind(card)?
            .ok_or_else(|| GameError::Corrupt(format!("card {card} has no kind")))?;
        let turn = i64::from(state.turn);
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.delete(
            n::DECK,
            row(&[int("card_id", card.0), int("position", position)])?,
        )?;
        ch.insert(
            n::HELD,
            row(&[
                int("card_id", card.0),
                int("player_id", p.0),
                int("bought_turn", turn),
            ])?,
        )?;
        ch.event(Event::CharterBought { player: p, kind });
        self.commit(ch)
    }

    fn charter_kind(&self, card: crate::domain::CardId) -> Result<Option<CharterKind>> {
        Ok(self
            .rel(n::CHARTER)?
            .tuples()
            .find(|t| t.get_typed::<i64>("card_id") == Some(card.0))
            .and_then(|t| crate::rel::text_of(t, "kind").and_then(CharterKind::parse)))
    }

    fn play_charter(&mut self, state: TurnState, action: &Action) -> Result<Vec<Event>> {
        let p = state.current;
        let kind = match action {
            Action::PlayWarden => CharterKind::Warden,
            Action::PlaySurveyor => CharterKind::Surveyor,
            Action::PlayBounty(..) => CharterKind::Bounty,
            _ => CharterKind::Decree,
        };
        if state.charter_played {
            return Err(GameError::IllegalMove(
                "only one charter may be played each turn".to_string(),
            ));
        }
        let (card, _, bought) = self
            .charters_held(p)?
            .into_iter()
            .find(|&(_, k, bought)| k == kind && bought < state.turn)
            .ok_or_else(|| {
                GameError::IllegalMove(format!("you hold no {kind} bought before this turn"))
            })?;
        let turn = i64::from(state.turn);
        let mut ch = Changes::new(state);
        ch.state.charter_played = true;
        ch.delete(
            n::HELD,
            row(&[
                int("card_id", card.0),
                int("player_id", p.0),
                int("bought_turn", i64::from(bought)),
            ])?,
        )?;
        ch.insert(
            n::PLAYED,
            row(&[
                int("card_id", card.0),
                int("player_id", p.0),
                int("played_turn", turn),
            ])?,
        )?;
        ch.event(Event::CharterPlayed { player: p, kind });
        match action {
            Action::PlayWarden => ch.state.phase = Phase::MoveStorm,
            Action::PlaySurveyor => {
                let left = cost::CAUSEWAYS_PER_PLAYER.saturating_sub(self.piece_counts(p)?.2);
                if left > 0 && !self.causeway_spots(p)?.is_empty() {
                    ch.state.phase = Phase::FreeCauseways;
                    ch.state.free_causeways = left.min(2);
                }
            }
            Action::PlayBounty(a, b) => {
                let bundle = Bundle::from_pairs(&[(*a, 1), (*b, 1)]);
                let mut ledger = self.ledger()?;
                ledger.receive(p, &bundle)?;
                ch.ledger = Some(ledger);
                ch.event(Event::Transferred {
                    to: Some(p),
                    from: None,
                    bundle,
                });
            }
            Action::PlayDecree(r) => {
                let mut ledger = self.ledger()?;
                let givers: Vec<(PlayerId, u32)> = ledger
                    .hands
                    .iter()
                    .filter(|&(&q, _)| q != p)
                    .map(|(&q, h)| (q, h[*r]))
                    .filter(|&(_, k)| k > 0)
                    .collect();
                for (q, k) in givers {
                    let bundle = Bundle::of(*r, k);
                    ledger.transfer(q, p, &bundle)?;
                    ch.event(Event::Transferred {
                        to: Some(p),
                        from: Some(q),
                        bundle,
                    });
                }
                // Everyone else gave all they had: the table now knows they
                // hold none, including those who gave nothing.
                let others: Vec<PlayerId> =
                    ledger.hands.keys().copied().filter(|&q| q != p).collect();
                for q in others {
                    ledger.reveal(q, *r, 0)?;
                }
                ch.ledger = Some(ledger);
            }
            _ => {}
        }
        self.commit(ch)
    }

    // ---- trade -------------------------------------------------------------------

    fn bank_trade(
        &mut self,
        state: TurnState,
        give: Resource,
        get: Resource,
    ) -> Result<Vec<Event>> {
        let p = state.current;
        if give == get {
            return Err(GameError::IllegalMove(
                "trade one resource for another".to_string(),
            ));
        }
        let rate = self.trade_rate(p, give)?;
        let paid = Bundle::of(give, rate);
        let got = Bundle::of(get, 1);
        let mut ledger = self.ledger()?;
        ledger.pay(p, &paid)?;
        ledger.receive(p, &got)?;
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.event(Event::Transferred {
            to: None,
            from: Some(p),
            bundle: paid,
        });
        ch.event(Event::Transferred {
            to: Some(p),
            from: None,
            bundle: got,
        });
        self.commit(ch)
    }

    /// Records an offer from the current player to `with` and waits for
    /// their answer. Whether `with` could pay is deliberately not checked
    /// (that would reveal their hand); only an acceptance needs it.
    fn offer_trade(
        &mut self,
        state: TurnState,
        with: PlayerId,
        give: &Bundle,
        get: &Bundle,
    ) -> Result<Vec<Event>> {
        let p = state.current;
        if with == p {
            return Err(GameError::IllegalMove(
                "you cannot trade with yourself".to_string(),
            ));
        }
        if !self.players()?.iter().any(|q| q.id == with) {
            return Err(GameError::IllegalMove(format!(
                "there is no player {with} to trade with"
            )));
        }
        if give.is_empty() || get.is_empty() {
            return Err(GameError::IllegalMove(
                "both sides of a trade must give something".to_string(),
            ));
        }
        if Resource::ALL.iter().any(|&r| give[r] > 0 && get[r] > 0) {
            return Err(GameError::IllegalMove(
                "a resource cannot be on both sides of a trade".to_string(),
            ));
        }
        let made = self.offers_made()?.len() as u32;
        if made >= cost::OFFERS_PER_TURN {
            return Err(GameError::IllegalMove(format!(
                "you have made {made} offers this turn, the most allowed; \
                 trade with the bank or end your turn"
            )));
        }
        let mut ledger = self.ledger()?;
        let hand = ledger.hand(p);
        if !hand.covers(give) {
            return Err(GameError::CannotAfford {
                need: *give,
                have: hand,
            });
        }
        // An offer is made openly, and the proposer must hold what they
        // give: the table learns that much of their hand.
        ledger.shows(p, give)?;
        let mut ch = Changes::new(state);
        ch.ledger = Some(ledger);
        ch.insert(
            n::OFFER,
            row(&[int("game_id", 1), int("responder", with.0)])?,
        )?;
        for (which, bundle) in [(side::GIVE, give), (side::GET, get)] {
            for (r, k) in bundle.iter() {
                ch.insert(
                    n::OFFER_LINE,
                    row(&[
                        int("game_id", 1),
                        text("side", which),
                        text("resource", r.name()),
                        int("amount", i64::from(k)),
                    ])?,
                )?;
            }
        }
        ch.insert(
            n::OFFERED,
            row(&[
                int("offer_no", i64::from(made + 1)),
                int("responder", with.0),
            ])?,
        )?;
        ch.state.phase = Phase::Offer;
        ch.event(Event::Offered {
            proposer: p,
            responder: with,
            give: *give,
            get: *get,
        });
        self.commit(ch)
    }

    /// The responder accepts (both sides change hands) or declines the
    /// pending offer; either way it is withdrawn and play returns to the
    /// main phase.
    fn answer_offer(&mut self, state: TurnState, accept: bool) -> Result<Vec<Event>> {
        let offer = self
            .offer()?
            .ok_or_else(|| GameError::Corrupt("the offer phase has no offer".to_string()))?;
        let (proposer, responder) = (offer.proposer, offer.responder);
        let mut ch = Changes::new(state);
        if accept {
            let mut ledger = self.ledger()?;
            ledger.transfer(responder, proposer, &offer.get)?;
            // `offer_within_the_proposers_hand` makes this infallible; were
            // it not, the error must not show the proposer's hand.
            ledger
                .transfer(proposer, responder, &offer.give)
                .map_err(|_| {
                    GameError::Corrupt("the proposer no longer holds the offered cards".to_string())
                })?;
            ch.ledger = Some(ledger);
            ch.event(Event::OfferAccepted {
                proposer,
                responder,
            });
            ch.event(Event::Transferred {
                to: Some(responder),
                from: Some(proposer),
                bundle: offer.give,
            });
            ch.event(Event::Transferred {
                to: Some(proposer),
                from: Some(responder),
                bundle: offer.get,
            });
        } else {
            // The offer is the latest made this turn: record its cards
            // under its number, so the refusal outlives a save.
            let offer_no = i64::try_from(self.offers_made()?.len())
                .map_err(|_| GameError::Corrupt("too many offers".to_string()))?;
            for (which, bundle) in [(side::GIVE, &offer.give), (side::GET, &offer.get)] {
                for (r, k) in bundle.iter() {
                    ch.insert(
                        n::DECLINED,
                        row(&[
                            int("offer_no", offer_no),
                            text("side", which),
                            text("resource", r.name()),
                            int("amount", i64::from(k)),
                        ])?,
                    )?;
                }
            }
            ch.event(Event::OfferDeclined {
                proposer,
                responder,
            });
        }
        ch.replace(n::OFFER_LINE, relation(heading(n::OFFER_LINE), [])?);
        ch.replace(n::OFFER, relation(heading(n::OFFER), [])?);
        ch.state.phase = Phase::Main;
        self.commit(ch)
    }

    fn end_turn(&mut self, state: TurnState) -> Result<Vec<Event>> {
        let players = self.players()?.len() as i64;
        let mut ch = Changes::new(state);
        let next = PlayerId((ch.state.current.0 + 1) % players);
        ch.state.current = next;
        ch.state.turn += 1;
        ch.state.phase = Phase::Roll;
        ch.state.rolled = false;
        ch.state.charter_played = false;
        ch.state.free_causeways = 0;
        ch.replace(n::DICE, relation(heading(n::DICE), [])?);
        // The next player starts with a fresh allowance of offers.
        ch.replace(n::DECLINED, relation(heading(n::DECLINED), [])?);
        ch.replace(n::OFFERED, relation(heading(n::OFFERED), [])?);
        ch.event(Event::TurnBegan {
            player: next,
            turn: ch.state.turn,
        });
        self.commit(ch)
    }

    // ---- follow-ups ------------------------------------------------------------------

    /// Leaves the free-causeway phase once no free causeway can be placed.
    fn settle(&mut self) -> Result<Vec<Event>> {
        let state = self.turn_state()?;
        if state.phase != Phase::FreeCauseways {
            return Ok(Vec::new());
        }
        let p = state.current;
        let stuck = state.free_causeways == 0
            || self.piece_counts(p)?.2 >= cost::CAUSEWAYS_PER_PLAYER
            || self.causeway_spots(p)?.is_empty();
        if !stuck {
            return Ok(Vec::new());
        }
        let mut ch = Changes::new(state);
        ch.state.free_causeways = 0;
        ch.state.phase = after_interlude(&ch.state);
        self.commit(ch)
    }

    /// Moves each award to whoever should hold it now.
    fn refresh_awards(&mut self) -> Result<Vec<Event>> {
        let state = self.turn_state()?;
        if matches!(state.phase, Phase::SetupOutpost | Phase::SetupCauseway) {
            return Ok(Vec::new());
        }
        let seats: Vec<PlayerId> = self.players()?.iter().map(|p| p.id).collect();
        let holders = self.awards()?;
        let longest = self.longest_causeways()?;
        let wardens = self.wardens_played()?;
        let mut ch = Changes::new(state);
        for (award, counts, minimum) in [
            (
                Award::GrandCauseway,
                seats
                    .iter()
                    .map(|p| longest.get(p).copied().unwrap_or(0))
                    .collect::<Vec<_>>(),
                cost::GRAND_CAUSEWAY_MIN,
            ),
            (
                Award::WardensBanner,
                seats
                    .iter()
                    .map(|p| wardens.get(p).copied().unwrap_or(0))
                    .collect(),
                cost::WARDENS_BANNER_MIN,
            ),
        ] {
            let holder = holders.get(&award).copied();
            let holder_index = holder.and_then(|h| seats.iter().position(|&s| s == h));
            let claimant = kernel::award_claimant(&counts, holder_index, minimum).map(|i| seats[i]);
            if claimant == holder {
                continue;
            }
            if let Some(h) = holder {
                ch.delete(n::AWARD, award_row(award, h)?)?;
            }
            if let Some(c) = claimant {
                ch.insert(n::AWARD, award_row(award, c)?)?;
            }
            ch.event(Event::AwardChanged {
                award,
                holder: claimant,
            });
        }
        if ch.events.is_empty() {
            return Ok(Vec::new());
        }
        self.commit(ch)
    }

    /// Ends the game if the current player has enough points.
    fn check_victory(&mut self) -> Result<Vec<Event>> {
        let state = self.turn_state()?;
        if matches!(
            state.phase,
            Phase::SetupOutpost | Phase::SetupCauseway | Phase::Over
        ) {
            return Ok(Vec::new());
        }
        let p = state.current;
        let points = self
            .scores()?
            .into_iter()
            .find(|s| s.player == p)
            .map_or(0, |s| s.total_points());
        if points < cost::POINTS_TO_WIN {
            return Ok(Vec::new());
        }
        let mut ch = Changes::new(state);
        ch.state.phase = Phase::Over;
        // A surveyor's free causeways still owed are forfeit.
        ch.state.free_causeways = 0;
        ch.insert(n::WINNER, row(&[int("player_id", p.0)])?)?;
        ch.event(Event::Won(p));
        self.commit(ch)
    }

    // ---- legal moves ------------------------------------------------------------------

    /// Every move `p` can make now, except trade offers to other players
    /// (their variety is unbounded; [`Action::OfferTrade`] is always worth
    /// trying in the main phase, until the turn's offers are used up).
    ///
    /// While an offer is pending, its responder may decline it, and accept
    /// it only if they hold what it asks for.
    ///
    /// Each listed move succeeds if applied now.
    ///
    /// # Errors
    ///
    /// A database error.
    pub fn legal_actions(&self, p: PlayerId) -> Result<Vec<Action>> {
        let state = self.turn_state()?;
        let mut out = Vec::new();
        if state.phase == Phase::Discard {
            if let Some(&owed) = self.discards_due()?.get(&p) {
                let hand = self.hand(p)?;
                discards(&hand, owed, 0, &mut Bundle::default(), &mut out);
            }
            return Ok(out);
        }
        if state.phase == Phase::Offer {
            if let Some(offer) = self.offer()?.filter(|o| o.responder == p) {
                if self.hand(p)?.covers(&offer.get) {
                    out.push(Action::AcceptTrade);
                }
                out.push(Action::DeclineTrade);
            }
            return Ok(out);
        }
        if p != state.current {
            return Ok(out);
        }
        match state.phase {
            Phase::SetupOutpost => {
                out.extend(
                    self.setup_outpost_spots()?
                        .into_iter()
                        .map(Action::BuildOutpost),
                );
            }
            Phase::SetupCauseway => {
                out.extend(
                    self.setup_causeway_spots(p)?
                        .into_iter()
                        .map(Action::BuildCauseway),
                );
            }
            Phase::Roll => {
                out.push(Action::Roll);
                out.extend(self.playable_charters(&state)?);
            }
            Phase::MoveStorm => {
                let storm = self.storm()?;
                // Relations are sets: sort, so the list is the same on every engine.
                for tile in crate::rel::ints(&self.rel(n::TILE)?, "tile_id")? {
                    let tile = TileId(tile);
                    if tile == storm {
                        continue;
                    }
                    let targets = self.raid_targets(tile, p)?;
                    if targets.is_empty() {
                        out.push(Action::MoveStorm { tile, victim: None });
                    } else {
                        out.extend(targets.into_iter().map(|v| Action::MoveStorm {
                            tile,
                            victim: Some(v),
                        }));
                    }
                }
            }
            Phase::FreeCauseways => {
                if self.piece_counts(p)?.2 < cost::CAUSEWAYS_PER_PLAYER {
                    out.extend(
                        self.causeway_spots(p)?
                            .into_iter()
                            .map(Action::BuildCauseway),
                    );
                }
            }
            Phase::Main => out.extend(self.main_phase_actions(&state)?),
            Phase::Discard | Phase::Offer | Phase::Over => {}
        }
        Ok(out)
    }

    fn main_phase_actions(&self, state: &TurnState) -> Result<Vec<Action>> {
        let p = state.current;
        let mut out = Vec::new();
        let ledger = self.ledger()?;
        let hand = ledger.hand(p);
        let (outposts, citadels, causeways) = self.piece_counts(p)?;
        if hand.covers(&cost::CAUSEWAY) && causeways < cost::CAUSEWAYS_PER_PLAYER {
            out.extend(
                self.causeway_spots(p)?
                    .into_iter()
                    .map(Action::BuildCauseway),
            );
        }
        if hand.covers(&cost::OUTPOST) && outposts < cost::OUTPOSTS_PER_PLAYER {
            out.extend(self.outpost_spots(p)?.into_iter().map(Action::BuildOutpost));
        }
        if hand.covers(&cost::CITADEL) && citadels < cost::CITADELS_PER_PLAYER {
            out.extend(
                self.buildings_of(p, BuildingKind::Outpost)?
                    .into_iter()
                    .map(Action::BuildCitadel),
            );
        }
        if hand.covers(&cost::CHARTER) && self.deck_size()? > 0 {
            out.push(Action::BuyCharter);
        }
        out.extend(self.playable_charters(state)?);
        for give in Resource::ALL {
            let rate = self.trade_rate(p, give)?;
            if hand[give] < rate {
                continue;
            }
            for get in Resource::ALL {
                if get != give && ledger.bank[get] > 0 {
                    out.push(Action::BankTrade { give, get });
                }
            }
        }
        out.push(Action::EndTurn);
        Ok(out)
    }

    fn playable_charters(&self, state: &TurnState) -> Result<Vec<Action>> {
        if state.charter_played {
            return Ok(Vec::new());
        }
        let kinds: BTreeSet<CharterKind> = self
            .charters_held(state.current)?
            .into_iter()
            .filter(|&(_, _, bought)| bought < state.turn)
            .map(|(_, k, _)| k)
            .collect();
        let bank = self.bank()?;
        let mut out = Vec::new();
        for kind in kinds {
            match kind {
                CharterKind::Warden => out.push(Action::PlayWarden),
                CharterKind::Surveyor => out.push(Action::PlaySurveyor),
                CharterKind::Decree => out.extend(Resource::ALL.map(Action::PlayDecree)),
                CharterKind::Bounty => {
                    for (i, &a) in Resource::ALL.iter().enumerate() {
                        for &b in &Resource::ALL[i..] {
                            if bank.covers(&Bundle::from_pairs(&[(a, 1), (b, 1)])) {
                                out.push(Action::PlayBounty(a, b));
                            }
                        }
                    }
                }
                CharterKind::Monument => {}
            }
        }
        Ok(out)
    }
}

/// Where play returns after a storm move or free causeways: before the roll
/// if the dice have not been rolled yet, otherwise the main phase.
const fn after_interlude(state: &TurnState) -> Phase {
    if state.rolled {
        Phase::Main
    } else {
        Phase::Roll
    }
}

/// The resource of the `n`th card of `hand` (cards ordered by resource).
fn nth_card(hand: &Bundle, mut n: u32) -> Option<Resource> {
    for (r, k) in hand.iter() {
        if n < k {
            return Some(r);
        }
        n -= k;
    }
    None
}

/// Every bundle of exactly `left` cards drawn from `hand`.
fn discards(hand: &Bundle, left: u32, slot: usize, acc: &mut Bundle, out: &mut Vec<Action>) {
    if slot == Resource::ALL.len() {
        if left == 0 {
            out.push(Action::Discard(*acc));
        }
        return;
    }
    let r = Resource::ALL[slot];
    for k in 0..=hand[r].min(left) {
        acc[r] = k;
        discards(hand, left - k, slot + 1, acc, out);
    }
    acc[r] = 0;
}

fn building_row(v: VertexId, p: PlayerId, kind: BuildingKind) -> Result<relvar::Tuple> {
    row(&[
        int("vertex_id", v.0),
        int("player_id", p.0),
        text("kind", kind.name()),
    ])
}

fn causeway_row(e: EdgeId, p: PlayerId) -> Result<relvar::Tuple> {
    row(&[int("edge_id", e.0), int("player_id", p.0)])
}

fn award_row(award: Award, p: PlayerId) -> Result<relvar::Tuple> {
    row(&[text("award", award.name()), int("player_id", p.0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nth_card_walks_resources_in_order() {
        let hand = Bundle::from_pairs(&[(Resource::Clay, 2), (Resource::Copper, 1)]);
        assert_eq!(nth_card(&hand, 0), Some(Resource::Clay));
        assert_eq!(nth_card(&hand, 1), Some(Resource::Clay));
        assert_eq!(nth_card(&hand, 2), Some(Resource::Copper));
        assert_eq!(nth_card(&hand, 3), None);
    }

    #[test]
    fn discards_enumerates_every_split() {
        let hand = Bundle::from_pairs(&[(Resource::Clay, 2), (Resource::Salt, 2)]);
        let mut out = Vec::new();
        discards(&hand, 2, 0, &mut Bundle::default(), &mut out);
        // {2 clay}, {1 clay 1 salt}, {2 salt}
        assert_eq!(out.len(), 3);
        for a in out {
            let Action::Discard(b) = a else {
                panic!("not a discard")
            };
            assert_eq!(b.total(), 2);
            assert!(hand.covers(&b));
        }
    }
}
