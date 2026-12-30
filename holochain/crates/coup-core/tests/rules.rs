use blackjack_core::{canonical_deck, Card};
use coup_core::{deal, dealer_defaults, settle, winnings, Coup, Game, Outcome, Side};

/// Cards by rank name; suits are irrelevant to both games.
fn cards(names: &str) -> Vec<Card> {
    names
        .split_whitespace()
        .map(|n| {
            let rank = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"]
                .iter()
                .position(|r| *r == n)
                .unwrap();
            Card::new(rank as u8, 0)
        })
        .collect()
}

/// Deal P B P B [third cards]; padded with cards that must not be used.
fn baccarat(names: &str) -> Coup {
    let mut draw = cards(names);
    draw.extend(cards("9 9 9"));
    deal(Game::Baccarat, &draw)
}

#[test]
fn dragon_tiger_compares_one_card_each_ace_low() {
    let d = |s| deal(Game::DragonTiger, &cards(s));
    assert_eq!(d("K Q").winner, Side::Dragon);
    assert_eq!(d("A 2").winner, Side::Tiger);
    assert_eq!(d("7 7").winner, Side::Tie);
    assert_eq!((d("K A").first_total, d("K A").second_total), (13, 1));
}

#[test]
fn baccarat_naturals_and_standing_hands_draw_nothing() {
    for (draw, totals, winner) in [
        ("9 2 K 3", (9, 5), Side::Player),   // player natural: banker may not draw
        ("2 4 K 4", (2, 8), Side::Banker),   // banker natural: player may not draw
        ("3 3 3 3", (6, 6), Side::Tie),
        ("3 K 4 6", (7, 6), Side::Player),   // player stands, banker stands on 6
    ] {
        let c = baccarat(draw);
        assert_eq!((c.first.len(), c.second.len()), (2, 2), "{draw}");
        assert_eq!((c.first_total, c.second_total), totals, "{draw}");
        assert_eq!(c.winner, winner, "{draw}");
    }
    // The player stands on 6 or 7: the banker draws to 5 or less.
    let c = baccarat("3 K 3 5 2");
    assert_eq!((c.first.len(), c.second.len(), c.second_total), (2, 3, 7));
}

/// The published banker table: rows are the banker's two-card total, columns
/// the worth of the player's third card, 0 to 9.
#[test]
fn baccarat_banker_third_card_table() {
    let table = [
        "DDDDDDDDDD", // 0
        "DDDDDDDDDD",
        "DDDDDDDDDD",
        "DDDDDDDDSD",
        "SSDDDDDDSS",
        "SSSSDDDDSS",
        "SSSSSSDDSS",
        "SSSSSSSSSS", // 7
    ];
    let name = |v: usize| ["K", "A", "2", "3", "4", "5", "6", "7", "8", "9"][v];
    for (b, row) in table.iter().enumerate() {
        for (third, want) in row.chars().enumerate() {
            let c = baccarat(&format!("K {} K K {}", name(b), name(third)));
            assert_eq!(c.first.len(), 3);
            assert_eq!(c.second.len() == 3, want == 'D', "banker {b}, third card {third}");
        }
    }
}

#[test]
fn payouts() {
    let pay = |game, draw: &str, side, bet| {
        let mut d = cards(draw);
        d.extend(cards("K K K K"));
        let r = settle(game, &deal(game, &d), side, bet);
        (r.outcome, r.delta)
    };
    use Game::*;
    use Outcome::*;
    assert_eq!(pay(DragonTiger, "K 2", Side::Dragon, 50), (Win, 50));
    assert_eq!(pay(DragonTiger, "K 2", Side::Tiger, 50), (Lose, -50));
    assert_eq!(pay(DragonTiger, "K 2", Side::Tie, 50), (Lose, -50));
    assert_eq!(pay(DragonTiger, "5 5", Side::Tie, 50), (Win, 400));
    assert_eq!(pay(DragonTiger, "5 5", Side::Tiger, 50), (HalfLost, -25));
    // Fractions go to the house.
    assert_eq!(pay(DragonTiger, "5 5", Side::Tiger, 25), (HalfLost, -13));
    assert_eq!(pay(DragonTiger, "5 5", Side::Tiger, 1), (HalfLost, -1));

    assert_eq!(pay(Baccarat, "9 2 K 3", Side::Player, 50), (Win, 50));
    assert_eq!(pay(Baccarat, "9 2 K 3", Side::Banker, 50), (Lose, -50));
    assert_eq!(pay(Baccarat, "2 4 K 4", Side::Banker, 100), (Win, 95));
    assert_eq!(pay(Baccarat, "2 4 K 4", Side::Banker, 10), (Win, 9));
    assert_eq!(pay(Baccarat, "3 3 3 3", Side::Banker, 50), (Push, 0));
    assert_eq!(pay(Baccarat, "3 3 3 3", Side::Tie, 50), (Win, 400));
}

#[test]
fn a_dealer_never_does_better_by_quitting() {
    let deck = canonical_deck();
    for game in [Game::DragonTiger, Game::Baccarat] {
        let (a, b) = game.hands();
        for i in 0..deck.len() {
            let mut draw = deck.clone();
            draw.rotate_left(i);
            let coup = deal(game, &draw);
            for side in [a, b, Side::Tie] {
                assert!(dealer_defaults(side, 99).delta >= settle(game, &coup, side, 99).delta);
            }
        }
    }
    assert_eq!(winnings(Side::Tie, 1_000_000), 8_000_000);
}

#[test]
fn only_the_games_own_sides_can_be_backed() {
    assert!(Game::Baccarat.offers(Side::Tie) && Game::DragonTiger.offers(Side::Tiger));
    assert!(!Game::Baccarat.offers(Side::Dragon) && !Game::DragonTiger.offers(Side::Banker));
}

/// Every way one deck can deal a baccarat coup, weighted exactly, against the
/// published single-deck odds: banker 45.96%, player 44.68%, tie 9.36%.
#[test]
fn baccarat_matches_the_published_odds() {
    // One card of each value 0..=9, and how many of that value a deck holds.
    let value = cards("K A 2 3 4 5 6 7 8 9");
    let mut left = [16u64, 4, 4, 4, 4, 4, 4, 4, 4, 4];
    let mut draw = Vec::new();
    let mut wins = [0u64; 3];
    fn walk(value: &[Card], left: &mut [u64; 10], draw: &mut Vec<Card>, ways: u64, wins: &mut [u64; 3]) {
        if draw.len() == 6 {
            let i = match deal(Game::Baccarat, draw).winner {
                Side::Banker => 0,
                Side::Player => 1,
                _ => 2,
            };
            wins[i] += ways;
            return;
        }
        for v in 0..10 {
            if left[v] == 0 {
                continue;
            }
            let w = ways * left[v];
            left[v] -= 1;
            draw.push(value[v]);
            walk(value, left, draw, w, wins);
            draw.pop();
            left[v] += 1;
        }
    }
    walk(&value, &mut left, &mut draw, 1, &mut wins);
    let total: u64 = wins.iter().sum();
    assert_eq!(total, 52 * 51 * 50 * 49 * 48 * 47);
    let pct = wins.map(|w| (w as f64 / total as f64 * 10_000.0).round() / 100.0);
    assert_eq!(pct, [45.96, 44.68, 9.36]);
}
