use blackjack_core::{canonical_deck, deal_order, joint_seed, shuffle_with_seed, Card};
use coup_core::{
    check_stakes, covers, dealer_defaults, seed_withheld, settle, winnings, Coup, Game, Hands,
    Outcome, Side, Stake, MAX_BET,
};

fn deal(game: Game, draw: &[Card]) -> Hands {
    match coup_core::deal(game, draw) {
        Coup::Hands(h) => h,
        _ => panic!("{game:?} is not played with two hands"),
    }
}

fn on(on: Side, amount: u32) -> Stake {
    Stake { on, amount }
}

/// Cards by rank name; suits are irrelevant to the games played with hands.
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
fn baccarat(names: &str) -> Hands {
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
        let r = settle(game, deal(game, &d).winner, &[on(side, bet)]);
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

const GAMES: [Game; 6] = [
    Game::DragonTiger,
    Game::Baccarat,
    Game::AndarBahar,
    Game::Roulette,
    Game::SicBo,
    Game::ThreeCardPoker,
];

/// Every spot there is, plus some there are not.
fn spots() -> Vec<Side> {
    use Side::*;
    let mut all = vec![Dragon, Tiger, Player, Banker, Tie, Andar, Bahar];
    all.extend([Red, Black, Even, Odd, Low, High]);
    all.extend((0..=40).map(Straight));
    all.extend((0..=5).flat_map(|n| [Dozen(n), Column(n)]));
    all.extend([Small, Big, AnyTriple, Roll([1, 1, 1]), Ante, PairPlus]);
    all.extend((0..=20).map(Total));
    all.extend((0..=8).flat_map(|n| [Single(n), Double(n), Triple(n)]));
    all.extend((0..=7).flat_map(|a| (0..=7).map(move |b| Combo(a, b))));
    all
}

fn offered(game: Game) -> Vec<Side> {
    spots().into_iter().filter(|s| game.offers(*s)).collect()
}

#[test]
fn a_dealer_never_does_better_by_quitting() {
    for game in GAMES {
        let sides = offered(game);
        for a in &sides {
            for b in &sides {
                let stakes = [on(*a, 99), on(*b, 40)];
                let stakes = if a == b { &stakes[..1] } else { &stakes[..] };
                let owed = dealer_defaults(game, stakes);
                assert_eq!(owed.outcome, Outcome::DealerForfeit);
                for w in game.winners() {
                    assert!(owed.delta >= settle(game, w, stakes).delta);
                }
            }
        }
    }
    // Red and black cannot both win.
    let hedged = [on(Side::Red, 50), on(Side::Black, 20)];
    assert_eq!(dealer_defaults(Game::Roulette, &hedged).delta, 30);
    // One chip on every pocket always loses one, which is no reason to pay up.
    let all: Vec<_> = (0..37).map(|n| on(Side::Straight(n), 1)).collect();
    assert_eq!(settle(Game::Roulette, Side::Straight(5), &all).delta, -1);
    assert_eq!(dealer_defaults(Game::Roulette, &all).delta, 0);
    assert_eq!(seed_withheld(&hedged).delta, -70);
    assert_eq!(winnings(Side::Straight(0), MAX_BET), 35_000_000);
}

#[test]
fn only_the_games_own_spots_can_be_backed() {
    let count = GAMES.map(|g| offered(g).len());
    assert_eq!(count, [3, 3, 2, 37 + 6 + 3 + 3, 2 + 14 + 3 * 6 + 1 + 15, 2]);
    assert!(!Game::Baccarat.offers(Side::Dragon) && !Game::DragonTiger.offers(Side::Banker));
    assert!(!Game::AndarBahar.offers(Side::Tie) && !Game::Roulette.offers(Side::Tie));

    use Side::*;
    let check = |stakes: &[Stake]| check_stakes(Game::Roulette, stakes);
    let err = |stakes: &[Stake]| check(stakes).unwrap_err();
    assert_eq!(check(&[on(Red, 1), on(Straight(0), MAX_BET - 1)]), Ok(()));
    assert!(err(&[]).contains("at least one"));
    assert!(err(&[on(Red, 5), on(Straight(37), 5)]).contains("no such bet"));
    assert!(err(&[on(Dozen(0), 5)]).contains("no such bet"));
    assert!(err(&[on(Red, 5), on(Odd, 5), on(Red, 5)]).contains("only once"));
    assert!(err(&[on(Red, 5), on(Odd, 0)]).contains("out of range"));
    assert!(err(&[on(Red, MAX_BET), on(Odd, 1)]).contains("out of range"));
    assert!(err(&[on(Red, u32::MAX), on(Odd, u32::MAX)]).contains("out of range"));
}

#[test]
fn andar_bahar_deals_in_turn_until_the_joker_is_matched() {
    let d = |s| deal(Game::AndarBahar, &cards(s));
    let c = d("7 K 2 7 9");
    assert_eq!((c.joker, c.first.len(), c.second.len()), (Some(cards("7")[0]), 2, 1));
    assert_eq!(c.winner, Side::Andar);
    let c = d("7 K 2 3 7 7");
    assert_eq!((c.first.len(), c.second.len(), c.winner), (2, 2, Side::Bahar));
    assert_eq!(d("7 7 7").winner, Side::Andar);

    let pay = |w, side, bet| settle(Game::AndarBahar, w, &[on(side, bet)]).delta;
    assert_eq!(pay(Side::Andar, Side::Andar, 100), 90);
    assert_eq!(pay(Side::Andar, Side::Andar, 15), 13); // the fraction goes to the house
    assert_eq!(pay(Side::Bahar, Side::Bahar, 100), 100);
    assert_eq!(pay(Side::Bahar, Side::Andar, 100), -100);
}

/// The three matching cards may be anywhere in the other 51. Andar wins when the
/// first of them is in an odd place; the published figure is 51.5%.
#[test]
fn andar_bahar_matches_the_published_odds_and_always_ends() {
    let mut other = cards("2 3 4 5 6 7 8 9 10 J Q K");
    other = other.iter().cycle().take(48).copied().collect();
    let (mut andar, mut all) = (0u32, 0u32);
    for i in 0..51 {
        for j in i + 1..51 {
            for k in j + 1..51 {
                // Only the first match matters; deal it once per place.
                if (j, k) == (i + 1, i + 2) {
                    let mut draw = cards("A");
                    draw.extend(&other[..i]);
                    draw.extend(cards("A A A"));
                    draw.extend(&other[i..]);
                    assert_eq!(draw.len(), 52);
                    let c = deal(Game::AndarBahar, &draw);
                    assert_eq!(c.first.len() + c.second.len(), i + 1);
                    assert_eq!(c.winner == Side::Andar, i % 2 == 0);
                }
                andar += u32::from(i % 2 == 0);
                all += 1;
            }
        }
    }
    let p = f64::from(andar) / f64::from(all);
    assert!((p - 0.515).abs() < 0.0005, "{p}");
}

#[test]
fn every_pocket_is_as_likely_as_the_next() {
    // Whichever pocket card comes first decides, however many blanks precede it.
    let deck = canonical_deck();
    let (pockets, blanks) = deck.split_at(37);
    for n in 0..37 {
        for before in [0, 1, 15] {
            let mut draw = blanks[..before].to_vec();
            draw.push(pockets[n]);
            draw.extend(pockets.iter().rev().filter(|c| **c != pockets[n]));
            draw.extend(&blanks[before..]);
            assert_eq!(coup_core::deal(Game::Roulette, &draw), Coup::Pocket(n as u8));
        }
    }
}

/// The whole way a real round goes: a sealed deck, dealt in the joint order.
#[test]
fn shuffled_decks_spin_and_roll_evenly() {
    let mut hits = [0u32; 37];
    let mut rolls = [0u32; 216];
    for i in 0..37_000u32 {
        let mut seed = [7u8; 32];
        seed[..4].copy_from_slice(&i.to_be_bytes());
        let deck = shuffle_with_seed(&seed);
        // Any 32 bytes do for the root here; only its being different matters.
        let order = deal_order(&seed, &joint_seed(&[seed, [i as u8; 32]]));
        let draw: Vec<Card> = order.into_iter().map(|k| deck[k as usize]).collect();
        let Coup::Pocket(n) = coup_core::deal(Game::Roulette, &draw) else {
            panic!("no pocket");
        };
        hits[n as usize] += 1;
        let Coup::Dice([a, b, c]) = coup_core::deal(Game::SicBo, &draw) else {
            panic!("no dice");
        };
        rolls[(a - 1) as usize * 36 + (b - 1) as usize * 6 + (c - 1) as usize] += 1;
    }
    // Chi-squared with 36 degrees of freedom: 68 is one chance in a thousand.
    let chi = |seen: &[u32]| -> f64 {
        let even = 37_000.0 / seen.len() as f64;
        seen.iter().map(|h| (f64::from(*h) - even).powi(2) / even).sum()
    };
    assert!(chi(&hits) < 68.0, "{}: {hits:?}", chi(&hits));
    // All 216 throws, so the dice neither favour a face nor follow each other;
    // with 215 degrees of freedom, 283 is one chance in a thousand.
    assert!(chi(&rolls) < 283.0, "{}: {rolls:?}", chi(&rolls));
}

#[test]
fn roulette_keeps_the_same_edge_on_every_spot() {
    for side in offered(Game::Roulette) {
        // One unit a spin over all 37 pockets loses exactly one: 1/37, or 2.70%.
        let net: i64 = Game::Roulette
            .winners()
            .into_iter()
            .map(|w| settle(Game::Roulette, w, &[on(side, 1)]).delta)
            .sum();
        assert_eq!(net, -1, "{side:?}");
    }
    use Side::*;
    let hits = |n| offered(Game::Roulette).into_iter().filter(|s| covers(*s, Straight(n))).collect::<Vec<_>>();
    assert_eq!(hits(0), [Straight(0)]);
    assert_eq!(hits(17), [Black, Odd, Low, Straight(17), Dozen(2), Column(2)]);
    assert_eq!(hits(36), [Red, Even, High, Straight(36), Dozen(3), Column(3)]);
}

#[test]
fn stakes_on_several_spots_settle_together() {
    use Side::*;
    let r = |w, stakes: &[Stake]| {
        let r = settle(Game::Roulette, w, stakes);
        (r.outcome, r.delta)
    };
    let bets = [on(Red, 20), on(Straight(17), 5), on(Dozen(2), 10)];
    assert_eq!(r(Straight(17), &bets), (Outcome::Win, -20 + 175 + 20));
    assert_eq!(r(Straight(1), &bets), (Outcome::Win, 20 - 5 - 10));
    assert_eq!(r(Straight(0), &bets), (Outcome::Lose, -35));
    assert_eq!(r(Straight(1), &[on(Red, 5), on(Black, 5)]), (Outcome::Push, 0));
    let both = [on(Player, 50), on(Tie, 10)];
    assert_eq!(settle(Game::Baccarat, Tie, &both).delta, 80);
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

#[test]
fn sic_bo_spots_win_when_they_should_and_favour_the_house() {
    use Side::*;
    let game = Game::SicBo;
    let d = |dice, side| settle(game, Roll(dice), &[on(side, 10)]).delta;
    assert_eq!((d([2, 3, 5], Small), d([2, 3, 5], Big)), (10, -10));
    assert_eq!((d([2, 2, 2], Small), d([5, 5, 5], Big)), (-10, -10)); // triples take both
    assert_eq!([[4, 1, 2], [4, 1, 4], [4, 4, 4], [1, 2, 3]].map(|r| d(r, Single(4))), [10, 20, 30, -10]);
    assert_eq!((d([6, 1, 6], Double(6)), d([6, 1, 6], Triple(6))), (100, -10));
    assert_eq!((d([3, 3, 3], Triple(3)), d([3, 3, 3], AnyTriple)), (1800, 300));
    assert_eq!((d([5, 1, 2], Combo(1, 5)), d([5, 5, 2], Combo(1, 5))), (50, -10));

    // What a unit on each spot loses over all 216 throws, by the published odds.
    let net = |side| -> i64 {
        let mut sum = 0;
        for i in 0..216u8 {
            let dice = [i / 36 + 1, i / 6 % 6 + 1, i % 6 + 1];
            sum += settle(game, Roll(dice), &[on(side, 1)]).delta;
        }
        sum
    };
    for n in 1..=6 {
        assert_eq!([Single(n), Double(n), Triple(n)].map(net), [-17, -40, -35]);
    }
    assert_eq!([Small, Big, AnyTriple, Combo(2, 5)].map(net), [-6, -6, -30, -36]);
    let totals: Vec<_> = (4..=17).map(|n| net(Total(n))).collect();
    assert_eq!(totals[..7], [-33, -30, -36, -21, -27, -41, -27]);
    assert!(totals.iter().eq(totals.iter().rev()));
}
