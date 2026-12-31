use blackjack_core::{canonical_deck, Card};
use coup_core::poker::{by_the_book, dealer_defaults, fold, qualifies, showdown, value, Category, Value};
use coup_core::{check_stakes, needed, Game, Outcome, Side, Stake};

/// Like "Ah Kh 10d".
fn hand(names: &str) -> Value {
    let cards: Vec<Card> = names
        .split_whitespace()
        .map(|n| {
            let (rank, suit) = n.split_at(n.len() - 1);
            let rank = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"]
                .iter()
                .position(|r| *r == rank)
                .unwrap();
            Card::new(rank as u8, "cdhs".find(suit).unwrap() as u8)
        })
        .collect();
    value(&[cards[0], cards[1], cards[2]])
}

fn bets(ante: u32, pair_plus: u32) -> Vec<Stake> {
    let mut stakes = vec![Stake { on: Side::Ante, amount: ante }];
    if pair_plus > 0 {
        stakes.push(Stake { on: Side::PairPlus, amount: pair_plus });
    }
    stakes
}

#[test]
fn hands_rank_in_the_right_order() {
    let ladder = [
        "5h 3c 2d", "Kh 9c 8d", "Ah 5c 3d", "Ah Kc Jd", // high cards
        "2h 2c Ad", "3h 2c 3d", "Kh 2c Kd", "Kh 3c Kd", "2h Ac Ad", // pairs
        "5h 3h 2h", "Ah Kh Jh", // flushes
        "Ah 2c 3d", "2h 3c 4d", "Qh Kc Ad", // straights: the ace plays low or high
        "2h 2c 2d", "Ah Ac Ad", // trips
        "Ah 2h 3h", "Qh Kh Ah", // straight flushes
    ];
    for pair in ladder.windows(2) {
        assert!(hand(pair[0]) < hand(pair[1]), "{pair:?}");
    }
    assert_eq!(hand("Ah Kc Jd"), hand("Jh As Kd"));
    assert_eq!(hand("Kh Ac 2d").0, Category::HighCard); // no going round the corner
    assert!(!qualifies(hand("Jh 10c 8d")) && qualifies(hand("Qh 3c 2d")) && qualifies(hand("2h 2c 3d")));
}

#[test]
fn a_hand_settles_by_the_book() {
    let play = |mine, dealer, ante, pp| {
        let r = showdown(&bets(ante, pp), hand(mine), hand(dealer));
        (r.outcome, r.delta)
    };
    use Outcome::*;
    assert_eq!(play("Kh 9c 8d", "Qh 9d 8c", 10, 0), (Win, 20));
    assert_eq!(play("Kh 9c 8d", "Ah 9d 8c", 10, 0), (Lose, -20));
    assert_eq!(play("Kh 9c 8d", "Kd 9d 8c", 10, 0), (Push, 0));
    // No queen: the ante is paid however bad the hand, the play bet returned.
    assert_eq!(play("5h 3c 2d", "Jh 9d 8c", 10, 0), (Win, 10));
    // The bonus is paid even to a hand that loses.
    assert_eq!(play("4h 5c 6d", "7h 7d 7c", 10, 0), (Lose, -10));
    assert_eq!(play("4h 4c 4d", "7h 7d 7c", 10, 0), (Win, 20));
    assert_eq!(play("4h 4c 9d", "7h 7d 7c", 10, 5), (Lose, -15));
    assert_eq!(play("4h 5h 6h", "Kh 7d 2c", 10, 5), (Win, 20 + 50 + 200));
    let r = fold(&bets(10, 5));
    assert_eq!((r.outcome, r.delta), (Fold, -15));
}

#[test]
fn stakes_need_an_ante_and_room_to_play_on() {
    let game = Game::ThreeCardPoker;
    assert_eq!(check_stakes(game, &bets(10, 5)), Ok(()));
    assert_eq!(needed(game, &bets(10, 5)), 25);
    assert_eq!(needed(Game::Roulette, &[Stake { on: Side::Red, amount: 10 }]), 10);
    let alone = [Stake { on: Side::PairPlus, amount: 5 }];
    assert!(check_stakes(game, &alone).unwrap_err().contains("needs an ante"));
}

/// Every hand against every other: what perfect play loses, against the published
/// 3.37% of the ante and 2.32% of Pair Plus. Also, quitting never pays a dealer.
#[test]
fn the_house_edge_is_the_published_one() {
    let deck = canonical_deck();
    let mut hands: Vec<(u64, Value)> = Vec::new();
    for i in 0..52 {
        for j in i + 1..52 {
            for k in j + 1..52 {
                hands.push((1 << i | 1 << j | 1 << k, value(&[deck[i], deck[j], deck[k]])));
            }
        }
    }
    assert_eq!(hands.len(), 22_100);
    let count = |c| hands.iter().filter(|h| h.1 .0 == c).count();
    use Category::*;
    let counts = [HighCard, Pair, Flush, Straight, Trips, StraightFlush].map(count);
    assert_eq!(counts, [16_440, 3_744, 1_096, 720, 52, 48]);

    let (ante, both) = (bets(1, 0), bets(1, 1));
    let folded = fold(&ante).delta * 18_424; // dealer hands left once you hold three
    let (mut total, mut seen, mut pair_plus) = (0i64, 0i64, 0i64);
    for (mask, mine) in &hands {
        let owed = dealer_defaults(&ante, Some(*mine)).delta;
        let mut played = 0;
        for (other, dealer) in &hands {
            if mask & other == 0 {
                let r = showdown(&ante, *mine, *dealer).delta;
                assert!(owed >= r);
                played += r;
            }
        }
        assert_eq!(played > folded, by_the_book(*mine), "{mine:?}");
        total += played.max(folded);
        seen += 18_424;
    }
    let edge = total as f64 / seen as f64 * -100.0;
    assert!((edge - 3.37).abs() < 0.005, "{edge}");
    let worst = hand("5h 3c 2d");
    for (_, mine) in &hands {
        pair_plus += showdown(&both, *mine, worst).delta - showdown(&ante, *mine, worst).delta;
        assert!(dealer_defaults(&both, None).delta >= dealer_defaults(&both, Some(*mine)).delta);
    }
    assert_eq!(pair_plus, -512); // of 22,100: 2.32%
}
