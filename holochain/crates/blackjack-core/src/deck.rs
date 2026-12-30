//! The canonical 52-card deck, hand values, the dealer's fixed drawing policy,
//! and round settlement. A direct port of `src/deck.ts`.
//!
//! A [`Card`] is two small integers: `rank` in `0..13` (`A,2,3,4,5,6,7,8,9,10,
//! J,Q,K`) and `suit` in `0..4` (`C,D,H,S`). These are exactly the bytes the
//! Merkle leaf hashes over, so the mapping is fixed and must not be reordered.

use serde::{Deserialize, Serialize};

pub const RANK_COUNT: u8 = 13;
pub const SUIT_COUNT: u8 = 4;
pub const DECK_SIZE: usize = 52;

/// House rule: the dealer stands on every 17, soft ones included.
pub const DEALER_STANDS_AT: u32 = 17;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct Card {
    pub rank: u8,
    pub suit: u8,
}

impl Card {
    pub fn new(rank: u8, suit: u8) -> Self {
        Card { rank, suit }
    }

    pub fn is_valid(&self) -> bool {
        self.rank < RANK_COUNT && self.suit < SUIT_COUNT
    }

    /// Card `i` of the canonical, unshuffled deck: rank cycles fastest.
    pub fn at(index: usize) -> Card {
        Card {
            rank: (index % RANK_COUNT as usize) as u8,
            suit: (index / RANK_COUNT as usize) as u8,
        }
    }

    /// The blackjack point value, with the ace reported as 11 (callers demote).
    fn points(&self) -> u32 {
        match self.rank {
            0 => 11,                 // ace
            9 | 10 | 11 | 12 => 10,  // 10, J, Q, K
            r => (r + 1) as u32,     // "2".."9"
        }
    }
}

/// The 52 cards in canonical order.
pub fn canonical_deck() -> Vec<Card> {
    (0..DECK_SIZE).map(Card::at).collect()
}

/// A legal deck is exactly one of each of the 52 rank/suit pairs.
pub fn is_legal_deck(cards: &[Card]) -> bool {
    if cards.len() != DECK_SIZE {
        return false;
    }
    let mut seen = [false; DECK_SIZE];
    for c in cards {
        if !c.is_valid() {
            return false;
        }
        let key = c.suit as usize * RANK_COUNT as usize + c.rank as usize;
        if seen[key] {
            return false;
        }
        seen[key] = true;
    }
    true
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HandValue {
    /// Best total not exceeding 21 where possible, else the minimum bust total.
    pub total: u32,
    /// True while an ace is still counted as 11.
    pub soft: bool,
    pub bust: bool,
}

/// The blackjack value of a hand, demoting aces from 11 to 1 as needed.
pub fn hand_value(cards: &[Card]) -> HandValue {
    let mut total: u32 = 0;
    let mut aces: u32 = 0;
    for c in cards {
        if c.rank == 0 {
            aces += 1;
        }
        total += c.points();
    }
    while total > 21 && aces > 0 {
        total -= 10;
        aces -= 1;
    }
    HandValue {
        total,
        soft: aces > 0,
        bust: total > 21,
    }
}

/// A natural: 21 on the first two cards.
pub fn is_blackjack(cards: &[Card]) -> bool {
    cards.len() == 2 && hand_value(cards).total == 21
}

/// Whether the dealer must take another card given the hand it holds.
pub fn dealer_must_hit(cards: &[Card]) -> bool {
    hand_value(cards).total < DEALER_STANDS_AT
}

/// Blackjack pays 3:2. A 10-chip bet returns 15 on a natural.
pub fn blackjack_payout(bet: u32) -> u32 {
    (bet as u64 * 3 / 2) as u32
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    PlayerBlackjack,
    PlayerWin,
    DealerBust,
    Push,
    DealerWin,
    PlayerBust,
    /// The dealer stopped playing (or broke a rule); the player is paid.
    DealerForfeit,
    /// The player stopped playing (or broke a rule); the stake is lost.
    PlayerForfeit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Settlement {
    pub outcome: Outcome,
    pub player_total: u32,
    pub dealer_total: u32,
    /// The player's chip change: positive is a player win.
    pub delta: i64,
}

/// Settle a finished round. `bet` is the amount actually at risk — already
/// doubled if the player doubled down.
pub fn settle_round(player_cards: &[Card], dealer_cards: &[Card], bet: u32) -> Settlement {
    let player = hand_value(player_cards);
    let dealer = hand_value(dealer_cards);
    let player_natural = is_blackjack(player_cards);
    let dealer_natural = is_blackjack(dealer_cards);
    let bet = bet as i64;

    let (outcome, delta) = if player_natural && dealer_natural {
        (Outcome::Push, 0)
    } else if player_natural {
        (Outcome::PlayerBlackjack, blackjack_payout(bet as u32) as i64)
    } else if player.bust {
        (Outcome::PlayerBust, -bet)
    } else if dealer_natural {
        (Outcome::DealerWin, -bet)
    } else if dealer.bust {
        (Outcome::DealerBust, bet)
    } else if player.total > dealer.total {
        (Outcome::PlayerWin, bet)
    } else if player.total < dealer.total {
        (Outcome::DealerWin, -bet)
    } else {
        (Outcome::Push, 0)
    };

    Settlement {
        outcome,
        player_total: player.total,
        dealer_total: dealer.total,
        delta,
    }
}

/// A deterministic Fisher–Yates shuffle keyed by a 32-byte seed. Used by the
/// dealer coordinator and tests to produce a shoe order; the fairness argument
/// is the commitment plus [`deal_order`], not this function.
pub fn shuffle_with_seed(seed: &[u8; 32]) -> Vec<Card> {
    let mut deck = canonical_deck();
    seeded_shuffle(&mut deck, seed);
    deck
}

/// What a player publishes with their bet: a commitment to a random seed.
pub fn seed_hash(seed: &[u8; 32]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"blackjack:seed:v1");
    h.update(seed);
    h.finalize().into()
}

/// Everyone's revealed seeds, in seat order, folded into one.
pub fn joint_seed(seeds: &[[u8; 32]]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"blackjack:jointseed:v1");
    for s in seeds {
        h.update(s);
    }
    h.finalize().into()
}

/// The order sealed positions are dealt in: the k-th card of the round is
/// sealed index `deal_order(root, joint_seed)[k]`.
///
/// This is what makes the shuffle fair without trusting the dealer. The deck
/// (`root`) is sealed first; players then commit to seeds; the dealer fixes
/// which bets are in; and only then are the seeds revealed. Nobody can choose
/// their part after learning the others', so the order is uniform if any one
/// participant's randomness is.
pub fn deal_order(root: &[u8; 32], joint_seed: &[u8; 32]) -> Vec<u16> {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"blackjack:dealorder:v1");
    h.update(root);
    h.update(joint_seed);
    let key: [u8; 32] = h.finalize().into();
    let mut order: Vec<u16> = (0..DECK_SIZE as u16).collect();
    seeded_shuffle(&mut order, &key);
    order
}

fn seeded_shuffle<T>(items: &mut [T], seed: &[u8; 32]) {
    use sha2::{Digest, Sha256};
    // A keystream of 64-bit words: SHA-256(seed ‖ counter).
    let mut counter: u64 = 0;
    let mut next_u64 = || {
        let mut h = Sha256::new();
        h.update(seed);
        h.update(counter.to_be_bytes());
        counter += 1;
        let d = h.finalize();
        let mut first8 = [0u8; 8];
        first8.copy_from_slice(&d[..8]);
        u64::from_be_bytes(first8)
    };
    for i in (1..items.len()).rev() {
        let j = (next_u64() % (i as u64 + 1)) as usize;
        items.swap(i, j);
    }
}
