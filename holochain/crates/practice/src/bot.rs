//! How a computer player bets at Hold'em.
//!
//! It is handed its own two cards and what everybody can see, and nothing else.
//! It plays the hand out at random a few hundred times to learn how often it
//! would win, and bets accordingly, now and then out of character.

use blackjack_core::deck::canonical_deck;
use blackjack_core::Card;
use holdem_core::hand::{Action, Hand, Options, Street};
use holdem_core::value::value;

use crate::holdem::BIG_BLIND;

const DEALS: u32 = 400;

/// Chance from the seed of one call (SplitMix64). The deck is shuffled by other means.
pub struct Chance(u64);

impl Chance {
    pub fn new(seed: &[u8; 32]) -> Self {
        Chance(seed.chunks(8).fold(0, |all, part| {
            all.rotate_left(17) ^ part.iter().fold(0, |n, b| n << 8 | u64::from(*b))
        }))
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// From 0 up to 1.
    fn share(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// What tells one computer player from another.
#[derive(Clone, Copy)]
pub struct Temper {
    /// Added to what it thinks of its cards.
    pub daring: f64,
    /// How often it bets with nothing.
    pub bluffs: f64,
}

/// The share of the pot that `own` can expect against `others` hands it knows nothing of.
fn equity(own: [Card; 2], board: &[Card], others: usize, chance: &mut Chance) -> f64 {
    let mut unseen = canonical_deck();
    unseen.retain(|c| !own.contains(c) && !board.contains(c));
    let to_come = 5 - board.len();
    let mut won = 0.0;
    for _ in 0..DEALS {
        for i in 0..to_come + 2 * others {
            let j = i + chance.below(unseen.len() - i);
            unseen.swap(i, j);
        }
        let worth = |hole: &[Card]| {
            let mut seven = [hole[0]; 7];
            seven[1] = hole[1];
            seven[2..2 + board.len()].copy_from_slice(board);
            seven[2 + board.len()..].copy_from_slice(&unseen[..to_come]);
            value(&seven)
        };
        let mine = worth(&own);
        let theirs = unseen[to_come..to_come + 2 * others].chunks(2).map(worth);
        let mut sharing = 1;
        let mut best = true;
        for v in theirs {
            best &= v <= mine;
            sharing += u32::from(v == mine);
        }
        if best {
            won += 1.0 / f64::from(sharing);
        }
    }
    won / f64::from(DEALS)
}

/// How good that is: 0 for an average hand, 1 for one that cannot lose, and the
/// same for like cards however many others there are.
fn strength(equity: f64, others: usize) -> f64 {
    let each = 1.0 / others as f64;
    let average = (1.0 / (others + 1) as f64).powf(each);
    (equity.powf(each) - average) / (1.0 - average)
}

/// What `seat` does, whose turn it is.
pub fn choose(
    hand: &Hand,
    options: Options,
    seat: usize,
    own: [Card; 2],
    board: &[Card],
    temper: Temper,
    chance: &mut Chance,
) -> Action {
    let others = hand.live().filter(|i| *i != seat).count();
    let equity = equity(own, board, others, chance);
    let strength = strength(equity, others) + temper.daring;
    let pot = f64::from(hand.pot());
    let call = f64::from(options.call);

    // Raise by a share of the pot, or all in once that would take most of the chips.
    let raise = |share: f64| {
        let (least, most) = options.raise_to?;
        let to = f64::from(hand.bet) + (pot + call) * share;
        let to = ((to / 5.0).round() as u32 * 5).clamp(least, most);
        let stack = hand.seats[seat].stack;
        let costs = to - hand.seats[seat].bet;
        if costs * 3 < stack * 2 {
            return Some(Action::RaiseTo(to));
        }
        (strength > 0.6).then_some(Action::RaiseTo(most))
    };
    let share = 0.5 + chance.share() * 0.4;
    let mood = chance.share();

    if options.call == 0 {
        let bluff = hand.street != Street::Preflop && others <= 2 && mood < temper.bluffs;
        let value = strength > 0.3 && mood < 0.85;
        return if bluff || value { raise(share) } else { None }.unwrap_or(Action::Check);
    }

    // Whoever bets has something, and the more they bet the better it is.
    let pressure = (call / pot).min(1.0);
    let blinds_only = hand.street == Street::Preflop && hand.bet <= BIG_BLIND;
    let (fear, enough) = if blinds_only { (0.0, 0.25) } else { (0.12 * pressure, 0.5) };
    if strength - fear > enough && mood < 0.7 {
        if let Some(action) = raise(share) {
            return action;
        }
    }
    let price = call / (pot + call);
    if equity + temper.daring / 2.0 - fear > price + 0.02 { Action::Call } else { Action::Fold }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVEN: Temper = Temper { daring: 0.0, bluffs: 0.0 };

    /// Ranks count from the ace at 0.
    fn c(rank: u8, suit: u8) -> Card {
        Card { rank, suit }
    }

    fn chance(n: u8) -> Chance {
        Chance::new(&[n; 32])
    }

    #[test]
    fn knows_what_cards_are_worth() {
        let near = |own, board: &[Card], others, expect: f64| {
            let e = equity(own, board, others, &mut chance(1));
            assert!((e - expect).abs() < 0.08, "{e} is not {expect}");
        };
        near([c(0, 0), c(0, 1)], &[], 1, 0.85);
        near([c(0, 0), c(0, 1)], &[], 5, 0.49);
        near([c(6, 0), c(1, 1)], &[], 1, 0.35);
        // A royal flush, and one on the board for everybody.
        let royal = [c(0, 0), c(12, 0), c(11, 0), c(10, 0), c(9, 0)];
        near([royal[0], royal[1]], &royal[2..], 3, 1.0);
        near([c(1, 1), c(2, 2)], &royal, 3, 0.25);
    }

    /// Facing a bet of everything, heads up.
    fn facing_all_in(own: [Card; 2], n: u8) -> Action {
        let mut hand = Hand::new(&[1000, 1000], 0, 5, 10).unwrap();
        hand.act(0, Action::RaiseTo(1000)).unwrap();
        choose(&hand, hand.options().unwrap(), 1, own, &[], EVEN, &mut chance(n))
    }

    #[test]
    fn folds_rubbish_and_stands_by_aces() {
        for n in 0..50 {
            assert_eq!(facing_all_in([c(6, 0), c(1, 1)], n), Action::Fold);
            assert_eq!(facing_all_in([c(0, 0), c(0, 1)], n), Action::Call);
        }
    }

    #[test]
    fn raises_with_good_cards_and_not_with_bad() {
        let raises = |own| {
            let hand = Hand::new(&[1000; 4], 0, 5, 10).unwrap();
            let act = |n| choose(&hand, hand.options().unwrap(), 3, own, &[], EVEN, &mut chance(n));
            (0..100).filter(|n| matches!(act(*n), Action::RaiseTo(_))).count()
        };
        assert!(raises([c(0, 0), c(0, 1)]) > 50);
        assert_eq!(raises([c(6, 0), c(1, 1)]), 0);
    }
}
