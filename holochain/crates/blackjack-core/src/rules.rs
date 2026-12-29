//! Replaying one hand from its transcript — the game-logic half of
//! `game-state.ts`'s `replayRound`, minus the crypto (the caller has already
//! verified each card's Merkle proof) and minus chip-balance threading (that
//! lives in the casino ledger).
//!
//! Given every card that was dealt, keyed by its sequence position, and the
//! ordered list of player actions, this decides whether the hand is still in
//! progress, has settled, or broke a rule the dealer or player must obey.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::deck::{
    dealer_must_hit, hand_value, is_blackjack, settle_round, Card, Settlement,
};

/// Opening deal sequence: player, dealer up-card, player, dealer hole.
pub const SEQ_PLAYER_A: u16 = 0;
pub const SEQ_DEALER_UP: u16 = 1;
pub const SEQ_PLAYER_B: u16 = 2;
pub const SEQ_DEALER_HOLE: u16 = 3;
pub const OPENING_DEALS: u16 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAction {
    Hit,
    Stand,
    Double,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandPhase {
    /// Waiting on the dealer to place one of the four opening cards.
    Dealing,
    /// Waiting on the player to choose a move.
    PlayerTurn,
    /// Waiting on the dealer to reveal the hole card or draw.
    DealerTurn,
}

/// Why a transcript is not a valid, settled hand.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleViolation {
    /// The player acted after their turn was already over (stand/bust/double/natural).
    PlayerActedAfterDone,
    /// `double` was taken on something other than the first two cards.
    DoubleNotOnFirstTwo,
    /// The dealer drew a card on a total it must stand on.
    DealerDrewOnStandingHand,
    /// The dealer drew after the player's hand was already resolved (bust/natural).
    DealerDrewAfterResolved,
    /// A card referenced by the deal sequence is missing from the transcript.
    MissingCard,
}

/// The result of replaying a transcript.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Replay {
    /// Still in progress; not enough evidence to settle. `dealer_cards` holds
    /// only what is face-up so far — the up-card, plus the hole and any draws
    /// once the dealer's turn has begun.
    InProgress {
        phase: HandPhase,
        player_cards: Vec<Card>,
        dealer_cards: Vec<Card>,
    },
    /// A complete, rule-abiding hand.
    Settled {
        settlement: Settlement,
        player_cards: Vec<Card>,
        dealer_cards: Vec<Card>,
        doubled: bool,
    },
    /// The transcript breaks a rule; it can never be a valid settled hand.
    Illegal(RuleViolation),
}

/// Replay a hand. `face_up` maps every dealt card's sequence position to the
/// card; `actions` is the gap-free ordered list of player moves.
pub fn replay(bet: u32, face_up: &BTreeMap<u16, Card>, actions: &[PlayerAction]) -> Replay {
    let at = |seq: u16| face_up.get(&seq).copied();

    // --- opening hands ---------------------------------------------------
    let (pa, du, pb) = match (at(SEQ_PLAYER_A), at(SEQ_DEALER_UP), at(SEQ_PLAYER_B)) {
        (Some(pa), Some(du), Some(pb)) => (pa, du, pb),
        _ => {
            return Replay::InProgress {
                phase: HandPhase::Dealing,
                player_cards: at(SEQ_PLAYER_A).into_iter().collect(),
                dealer_cards: at(SEQ_DEALER_UP).into_iter().collect(),
            }
        }
    };

    let mut player_cards: Vec<Card> = vec![pa, pb];
    let player_natural = is_blackjack(&player_cards);

    // --- player actions -----------------------------------------------------
    let mut next_seq = OPENING_DEALS;
    let mut doubled = false;
    let mut player_done = player_natural;

    for act in actions {
        if player_done {
            return Replay::Illegal(RuleViolation::PlayerActedAfterDone);
        }
        match act {
            PlayerAction::Stand => {
                player_done = true;
            }
            PlayerAction::Hit | PlayerAction::Double => {
                if matches!(act, PlayerAction::Double) && player_cards.len() != 2 {
                    return Replay::Illegal(RuleViolation::DoubleNotOnFirstTwo);
                }
                let Some(c) = at(next_seq) else {
                    return Replay::InProgress {
                        phase: HandPhase::PlayerTurn,
                        player_cards,
                        dealer_cards: vec![du],
                    };
                };
                player_cards.push(c);
                next_seq += 1;
                if matches!(act, PlayerAction::Double) {
                    doubled = true;
                    player_done = true;
                } else if hand_value(&player_cards).bust {
                    player_done = true;
                }
            }
        }
        if player_done {
            break;
        }
    }

    if !player_done {
        return Replay::InProgress {
            phase: HandPhase::PlayerTurn,
            player_cards,
            dealer_cards: vec![du],
        };
    }

    // --- dealer turn ------------------------------------------------------
    let Some(hole) = at(SEQ_DEALER_HOLE) else {
        return Replay::InProgress {
            phase: HandPhase::DealerTurn,
            player_cards,
            dealer_cards: vec![du],
        };
    };
    let mut dealer_cards: Vec<Card> = vec![du, hole];

    let player_bust = hand_value(&player_cards).bust;
    let dealer_plays = !player_bust && !player_natural;

    let mut ds = next_seq;
    if dealer_plays {
        while dealer_must_hit(&dealer_cards) {
            let Some(c) = at(ds) else {
                return Replay::InProgress {
                    phase: HandPhase::DealerTurn,
                    player_cards,
                    dealer_cards,
                };
            };
            dealer_cards.push(c);
            ds += 1;
        }
        if face_up.contains_key(&ds) {
            return Replay::Illegal(RuleViolation::DealerDrewOnStandingHand);
        }
    } else if face_up.contains_key(&ds) {
        return Replay::Illegal(RuleViolation::DealerDrewAfterResolved);
    }

    // --- settlement ----------------------------------------------------
    let at_risk = if doubled { bet * 2 } else { bet };
    let settlement = settle_round(&player_cards, &dealer_cards, at_risk);

    Replay::Settled {
        settlement,
        player_cards,
        dealer_cards,
        doubled,
    }
}
