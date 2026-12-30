//! Three Card Poker: an ante against the dealer's hand, with a choice to make.
//!
//! You see your three cards, then either fold, or play by staking as much again.
//! The dealer needs a queen or better for the play bet to count.

use blackjack_core::Card;
use serde::{Deserialize, Serialize};

use crate::{BetResult, Outcome, Side, Stake};

/// Weakest first. With three cards a straight is rarer than a flush.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    HighCard,
    Pair,
    Flush,
    Straight,
    Trips,
    StraightFlush,
}

/// What a hand is worth: bigger is better, equal is a tie.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Value(pub Category, [u8; 3]);

const QUEEN: u8 = 12;
const ACE: u8 = 14;

pub fn value(hand: &[Card; 3]) -> Value {
    let mut ranks = hand.map(|c| if c.rank == 0 { ACE } else { c.rank + 1 });
    ranks.sort_unstable_by(|a, b| b.cmp(a));
    let [a, b, c] = ranks;
    let flush = hand.iter().all(|h| h.suit == hand[0].suit);
    // The ace also plays low, below a two and a three.
    let low = ranks == [ACE, 3, 2];
    let straight = low || (a == b + 1 && b == c + 1);
    let category = match (flush, straight) {
        (true, true) => Category::StraightFlush,
        _ if a == c => Category::Trips,
        (_, true) => Category::Straight,
        (true, _) => Category::Flush,
        _ if a == b || b == c => Category::Pair,
        _ => Category::HighCard,
    };
    let order = if low {
        [3, 2, 1]
    } else if category == Category::Pair {
        [b, if a == b { c } else { a }, 0] // the pair first, then the odd card
    } else {
        ranks
    };
    Value(category, order)
}

/// A dealer without at least a queen pays the ante and leaves the play bet alone.
pub fn qualifies(dealer: Value) -> bool {
    dealer.0 > Category::HighCard || dealer.1[0] >= QUEEN
}

/// Whether to play a hand: Q-6-4 or better is right, whatever the bets. A player
/// who runs out of time is played this way, so a dealer who knows the cards gains
/// nothing by holding them back until it is too late to choose.
pub fn by_the_book(hand: Value) -> bool {
    hand >= Value(Category::HighCard, [QUEEN, 6, 4])
}

/// What a played ante earns for a good hand, whatever the dealer holds.
fn ante_bonus(hand: Category) -> i64 {
    match hand {
        Category::StraightFlush => 5,
        Category::Trips => 4,
        Category::Straight => 1,
        _ => 0,
    }
}

/// Pair Plus: a side bet on your own three cards.
fn pair_plus(hand: Category) -> i64 {
    match hand {
        Category::StraightFlush => 40,
        Category::Trips => 30,
        Category::Straight => 6,
        Category::Flush => 4,
        Category::Pair => 1,
        Category::HighCard => -1,
    }
}

fn on(stakes: &[Stake], side: Side) -> i64 {
    stakes
        .iter()
        .find(|s| s.on == side)
        .map_or(0, |s| i64::from(s.amount))
}

/// What the player's own cards bring in, before the dealer's are seen.
fn own(stakes: &[Stake], hand: Category) -> i64 {
    on(stakes, Side::Ante) * ante_bonus(hand) + on(stakes, Side::PairPlus) * pair_plus(hand)
}

pub fn fold(stakes: &[Stake]) -> BetResult {
    BetResult {
        outcome: Outcome::Fold,
        delta: -i64::from(crate::total(stakes)),
    }
}

/// Settle a hand that was played.
pub fn showdown(stakes: &[Stake], hand: Value, dealer: Value) -> BetResult {
    let ante = on(stakes, Side::Ante);
    let against_dealer = match hand.cmp(&dealer) {
        _ if !qualifies(dealer) => ante,
        std::cmp::Ordering::Greater => 2 * ante,
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Less => -2 * ante,
    };
    let delta = against_dealer + own(stakes, hand.0);
    BetResult {
        outcome: match delta.signum() {
            1 => Outcome::Win,
            0 => Outcome::Push,
            _ => Outcome::Lose,
        },
        delta,
    }
}

/// What the dealer owes for quitting: the most a hand could still have made.
/// `hand` is `None` if it never showed the player their cards.
pub fn dealer_defaults(stakes: &[Stake], hand: Option<Value>) -> BetResult {
    let hand = hand.map_or(Category::StraightFlush, |v| v.0);
    BetResult {
        outcome: Outcome::DealerForfeit,
        delta: (2 * on(stakes, Side::Ante) + own(stakes, hand)).max(0),
    }
}
