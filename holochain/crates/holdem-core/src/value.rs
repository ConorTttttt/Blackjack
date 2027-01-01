//! The best five-card hand out of seven.

use serde::{Deserialize, Serialize};

use crate::Card;

/// Weakest first. A royal flush is just the highest straight flush.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    HighCard,
    Pair,
    TwoPair,
    Trips,
    Straight,
    Flush,
    FullHouse,
    Quads,
    StraightFlush,
}

/// What a hand is worth: bigger is better, equal is a split. The ranks are the
/// ones that decide it, most important first, with the ace as 14.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub struct Value(pub Category, pub [u8; 5]);

const ACE: u8 = 14;

fn rank(c: &Card) -> u8 {
    if c.rank == 0 { ACE } else { c.rank + 1 }
}

/// The top card of the best straight among `ranks`, a set of bits.
fn straight(ranks: u16) -> Option<u8> {
    // The ace also plays low, below a two.
    let ranks = ranks | (ranks >> ACE & 1) << 1;
    (5..=ACE).rev().find(|top| {
        let five = 0b11111 << (top - 4);
        ranks & five == five
    })
}

fn bits<'a>(cards: impl Iterator<Item = &'a Card>) -> u16 {
    cards.fold(0, |set, c| set | 1 << rank(c))
}

/// The best hand in `cards`: five, six or seven different ones.
pub fn value(cards: &[Card]) -> Value {
    debug_assert!((5..=7).contains(&cards.len()));
    let suited = (0..4).find(|s| cards.iter().filter(|c| c.suit == *s).count() >= 5);
    let flush = suited.map(|s| bits(cards.iter().filter(|c| c.suit == s)));
    if let Some(top) = flush.and_then(straight) {
        return Value(Category::StraightFlush, [top, 0, 0, 0, 0]);
    }

    let mut count = [0u8; ACE as usize + 1];
    for c in cards {
        count[rank(c) as usize] += 1;
    }
    let high = |n: u8, not: [u8; 2]| {
        (2..=ACE).rev().find(|r| count[*r as usize] >= n && !not.contains(r)).unwrap_or(0)
    };
    // The highest cards left over, once those in `used` are taken out.
    let kickers = |category, used: [u8; 2], n: usize| {
        let mut out = [0; 5];
        let start = used.iter().filter(|r| **r != 0).count();
        out[..2].copy_from_slice(&used);
        let rest = (2..=ACE).rev().filter(|r| count[*r as usize] > 0 && !used.contains(r));
        for (slot, r) in out[start..start + n].iter_mut().zip(rest) {
            *slot = r;
        }
        Value(category, out)
    };

    let quads = high(4, [0; 2]);
    if quads != 0 {
        return kickers(Category::Quads, [quads, 0], 1);
    }
    let trips = high(3, [0; 2]);
    let pair = high(2, [trips, 0]);
    if trips != 0 && pair != 0 {
        return kickers(Category::FullHouse, [trips, pair], 0);
    }
    if let Some(set) = flush {
        let mut out = [0; 5];
        for (slot, r) in out.iter_mut().zip((2..=ACE).rev().filter(|r| set >> r & 1 == 1)) {
            *slot = r;
        }
        return Value(Category::Flush, out);
    }
    if let Some(top) = straight(bits(cards.iter())) {
        return Value(Category::Straight, [top, 0, 0, 0, 0]);
    }
    if trips != 0 {
        return kickers(Category::Trips, [trips, 0], 2);
    }
    let second = high(2, [pair, 0]);
    match (pair, second) {
        (0, _) => kickers(Category::HighCard, [0; 2], 5),
        (_, 0) => kickers(Category::Pair, [pair, 0], 3),
        _ => kickers(Category::TwoPair, [pair, second], 1),
    }
}
