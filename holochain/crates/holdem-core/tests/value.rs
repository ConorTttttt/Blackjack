use std::collections::HashMap;

use holdem_core::value::{value, Category, Value};
use holdem_core::Card;

fn hand(s: &str) -> Vec<Card> {
    let card = |c: &str| {
        let (r, s) = c.split_at(1);
        Card::new("A23456789TJQK".find(r).unwrap() as u8, "cdhs".find(s).unwrap() as u8)
    };
    s.split(' ').map(card).collect()
}

/// The plain textbook ranking of five cards, written without looking at `value`.
fn plain(five: &[Card]) -> (u8, Vec<u8>) {
    let mut count: HashMap<u8, u8> = HashMap::new();
    for c in five {
        *count.entry(if c.rank == 0 { 14 } else { c.rank + 1 }).or_default() += 1;
    }
    let mut by: Vec<(u8, u8)> = count.into_iter().map(|(r, n)| (n, r)).collect();
    by.sort_by(|a, b| b.cmp(a));
    let shape: Vec<u8> = by.iter().map(|x| x.0).collect();
    let mut ranks: Vec<u8> = by.iter().map(|x| x.1).collect();
    let flush = five.iter().all(|c| c.suit == five[0].suit);
    if ranks == [14, 5, 4, 3, 2] {
        ranks = vec![5, 4, 3, 2, 1];
    }
    let straight = ranks.len() == 5 && ranks[0] - ranks[4] == 4;
    let class = match shape.as_slice() {
        _ if straight && flush => 8,
        [4, 1] => 7,
        [3, 2] => 6,
        _ if flush => 5,
        _ if straight => 4,
        [3, 1, 1] => 3,
        [2, 2, 1] => 2,
        [2, 1, 1, 1] => 1,
        _ => 0,
    };
    (class, ranks)
}

fn best_of(cards: &[Card]) -> (u8, Vec<u8>) {
    let n = cards.len();
    let fives = (0u32..1 << n).filter(|m| m.count_ones() == 5);
    let pick = |m: u32| (0..n).filter(|i| m >> i & 1 == 1).map(|i| cards[i]).collect::<Vec<_>>();
    fives.map(|m| plain(&pick(m))).max().unwrap()
}

#[test]
fn every_five_card_hand_falls_in_the_right_class() {
    let mut found = [0u32; 9];
    let c: Vec<_> = (0..52).map(Card::at).collect();
    for a in 0..52 {
        for b in 0..a {
            for d in 0..b {
                for e in 0..d {
                    for f in 0..e {
                        found[value(&[c[a], c[b], c[d], c[e], c[f]]).0 as usize] += 1;
                    }
                }
            }
        }
    }
    // The well-known counts, out of 2,598,960.
    assert_eq!(found, [1_302_540, 1_098_240, 123_552, 54_912, 10_200, 5_108, 3_744, 624, 40]);
}

#[test]
fn seven_cards_rank_as_their_best_five() {
    let mut x = 12345u64;
    let mut deal = || {
        let mut deck: Vec<_> = (0..52).map(Card::at).collect();
        for i in 0..9 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            deck.swap(i, i + (x >> 33) as usize % (52 - i));
        }
        deck
    };
    for _ in 0..40_000 {
        let deck = deal();
        // Two players who share a board, as at the table.
        let (a, b) = (&deck[..7], &deck[2..9]);
        let (va, vb) = (value(a), value(b));
        assert_eq!(va.0 as u8, best_of(a).0, "{a:?}");
        assert_eq!(va.cmp(&vb), best_of(a).cmp(&best_of(b)), "{a:?} against {b:?}");
    }
}

#[test]
fn the_awkward_ones() {
    let v = |s| value(&hand(s));
    assert_eq!(v("Ac 2d 3h 4s 5c Kd Kh"), Value(Category::Straight, [5, 0, 0, 0, 0]));
    assert_eq!(v("Qc Kd Ah 2s 3c 7d 8h").0, Category::HighCard, "no going round the corner");
    assert_eq!(v("Ah 2h 3h 4h 5h 6c 7c"), Value(Category::StraightFlush, [5, 0, 0, 0, 0]));
    assert_eq!(v("3c 3d 3h 9s 9c 9d 2h"), Value(Category::FullHouse, [9, 3, 0, 0, 0]));
    assert_eq!(v("Ac Ad Kh Ks Qc Qd Jh"), Value(Category::TwoPair, [14, 13, 12, 0, 0]));
    assert_eq!(v("2c 2d 2h 2s Ac Ad Ah"), Value(Category::Quads, [2, 14, 0, 0, 0]));
}
