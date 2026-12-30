//! One round at a table: up to [`MAX_PLAYERS`] hands against one dealer hand,
//! all dealt from one shoe.
//!
//! [`play`] turns what has been dealt and decided so far into the state of the
//! round. It is total: every input has an answer, so no combination of entries
//! can leave a round stuck.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::deck::{
    blackjack_payout, dealer_must_hit, hand_value, is_blackjack, settle_round, Card, Outcome,
};

pub const MAX_PLAYERS: usize = 5;

/// Every hand, the dealer's included, draws from its own lane of the deal order:
/// lane `i` is positions `i * LANE .. (i + 1) * LANE`, the dealer's last.
///
/// This is what lets strangers share a dealer. With one common draw pile, a
/// dealer (who knows the deck) could tip off an accomplice when to hit so that
/// others, or the dealer, get a different card. Here no choice at one hand can
/// touch another, so everyone may also play at once.
///
/// Six lanes of eight fit one deck. A hand that somehow reaches eight cards
/// without 21 simply stands.
pub const LANE: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerAction {
    Hit,
    Stand,
    Double,
}

/// The deal position of card `k` of lane `lane`.
pub fn seq_of(lane: usize, k: usize) -> u16 {
    (lane * LANE + k) as u16
}

/// Where the hole card sits in the deal.
pub fn hole_seq(players: usize) -> u16 {
    seq_of(players, 1)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Next {
    /// Waiting on the dealer for this hand's next card.
    Card,
    /// Waiting on the player to decide.
    Decide,
    /// Nothing more to come.
    Done,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hand {
    pub cards: Vec<Card>,
    pub doubled: bool,
    /// How many of the player's actions took effect; the next is step `used`.
    pub used: usize,
    pub next: Next,
}

impl Hand {
    fn natural(&self) -> bool {
        is_blackjack(&self.cards)
    }
    fn bust(&self) -> bool {
        hand_value(&self.cards).bust
    }
    fn stake(&self, bet: u32) -> u32 {
        if self.doubled {
            bet * 2
        } else {
            bet
        }
    }
}

/// A card the dealer must place now.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Owed {
    pub seq: u16,
    /// False only for the hole card's first, face-down appearance.
    pub face_up: bool,
    /// The player's hand it is for, if it answers a player's decision.
    pub hand: Option<usize>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Round {
    pub hands: Vec<Hand>,
    /// The dealer's face-up cards.
    pub dealer: Vec<Card>,
    pub owed: Vec<Owed>,
    /// The dealer placed a card nobody asked for. Nothing can repair that.
    pub fault: bool,
}

impl Round {
    pub fn played_out(&self) -> bool {
        !self.fault && self.owed.is_empty() && self.hands.iter().all(|h| h.next == Next::Done)
    }
}

/// Work out the state of a round. `actions[i]` are hand `i`'s decisions in
/// order; any beyond the end of its play are ignored.
pub fn play(
    face_up: &BTreeMap<u16, Card>,
    hole_dealt: bool,
    actions: &[Vec<PlayerAction>],
) -> Round {
    let n = actions.len();
    let hole = hole_seq(n);
    let at = |lane: usize, k: usize| face_up.get(&seq_of(lane, k)).copied();
    let owe = |lane: usize, k: usize, hand| Owed {
        seq: seq_of(lane, k),
        face_up: true,
        hand,
    };

    // --- opening: two cards each, the up-card, the hole marker ------------
    let mut owed = Vec::new();
    for k in 0..2 {
        for lane in 0..n {
            if at(lane, k).is_none() {
                owed.push(owe(lane, k, None));
            }
        }
        if k == 0 && at(n, 0).is_none() {
            owed.push(owe(n, 0, None));
        }
    }
    if !hole_dealt && !face_up.contains_key(&hole) {
        owed.push(Owed {
            seq: hole,
            face_up: false,
            hand: None,
        });
    }
    let opened = owed.is_empty();

    // --- every player's hand, independently --------------------------------
    let mut hands = Vec::with_capacity(n);
    for (lane, acts) in actions.iter().enumerate() {
        let mut hand = Hand {
            cards: (0..2).map_while(|k| at(lane, k)).collect(),
            doubled: false,
            used: 0,
            next: Next::Card,
        };
        while opened {
            hand.next = Next::Done;
            if hand.doubled || hand.cards.len() == LANE || hand_value(&hand.cards).total >= 21 {
                break;
            }
            let Some(act) = acts.get(hand.used) else {
                hand.next = Next::Decide;
                break;
            };
            hand.used += 1;
            if *act == PlayerAction::Stand {
                break;
            }
            // A late double is just a hit.
            hand.doubled = *act == PlayerAction::Double && hand.cards.len() == 2;
            match at(lane, hand.cards.len()) {
                Some(card) => hand.cards.push(card),
                None => {
                    owed.push(owe(lane, hand.cards.len(), Some(lane)));
                    hand.next = Next::Card;
                    break;
                }
            }
        }
        hands.push(hand);
    }

    // --- the dealer, once everyone is finished ---------------------------
    let mut dealer: Vec<Card> = at(n, 0).into_iter().collect();
    if opened && hands.iter().all(|h| h.next == Next::Done) {
        let contested = hands.iter().any(|h| !h.bust() && !h.natural());
        while dealer.len() < 2
            || (contested && dealer.len() < LANE && dealer_must_hit(&dealer))
        {
            match at(n, dealer.len()) {
                Some(card) => dealer.push(card),
                None => {
                    owed.push(owe(n, dealer.len(), None));
                    break;
                }
            }
        }
    }

    // Showing the hole early only helps the players; any other card must be one
    // that was called for.
    let used = |seq: u16| {
        let (lane, k) = (seq as usize / LANE, seq as usize % LANE);
        seq == hole
            || match lane.cmp(&n) {
                std::cmp::Ordering::Less => k < hands[lane].cards.len().max(2),
                std::cmp::Ordering::Equal => k < dealer.len(),
                std::cmp::Ordering::Greater => false,
            }
    };
    let fault = !face_up.keys().all(|seq| used(*seq));
    Round {
        hands,
        dealer,
        owed,
        fault,
    }
}

/// What one bet came to. `delta` is signed for the player.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct HandResult {
    pub outcome: Outcome,
    pub delta: i64,
    pub player_total: u32,
}

/// Settle hand `i` of a finished round.
pub fn settle_hand(round: &Round, i: usize, bet: u32) -> HandResult {
    let hand = &round.hands[i];
    let s = settle_round(&hand.cards, &round.dealer, hand.stake(bet));
    HandResult {
        outcome: s.outcome,
        delta: s.delta,
        player_total: s.player_total,
    }
}

/// What the dealer owes hand `i` for abandoning or spoiling the round. At least
/// the whole stake, whatever the hand was worth, so quitting never pays.
pub fn dealer_defaults(round: &Round, i: usize, bet: u32) -> HandResult {
    let hand = &round.hands[i];
    let owed = if hand.natural() {
        blackjack_payout(bet)
    } else {
        hand.stake(bet)
    };
    HandResult {
        outcome: Outcome::DealerForfeit,
        delta: i64::from(owed),
        player_total: hand_value(&hand.cards).total,
    }
}

/// The stake of a player who locked in a seed and never revealed it.
pub fn seed_withheld(bet: u32) -> HandResult {
    HandResult {
        outcome: Outcome::PlayerForfeit,
        delta: -i64::from(bet),
        player_total: 0,
    }
}
