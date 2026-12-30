//! Ported from `src/rules-test.ts` — the deck rules, the shoe commitment, and
//! transcript replay. These run with plain `cargo test`, no Holochain.

use std::collections::BTreeMap;

use blackjack_core::deck::{
    canonical_deck, dealer_must_hit, hand_value, is_blackjack, is_legal_deck, settle_round, Card,
    Outcome,
};
use blackjack_core::merkle::{
    build_layers, card_proof, reveal_matches_root, shoe_root, verify_card_proof, CardProof,
};

/// `card("10", "C")` style helper matching the TS test's `c(...)`.
fn card(rank: &str, suit: &str) -> Card {
    let r = match rank {
        "A" => 0,
        "10" => 9,
        "J" => 10,
        "Q" => 11,
        "K" => 12,
        n => n.parse::<u8>().unwrap() - 1, // "2".."9" -> 1..8
    };
    let s = match suit {
        "C" => 0,
        "D" => 1,
        "H" => 2,
        "S" => 3,
        _ => unreachable!(),
    };
    Card::new(r, s)
}

/// A legal 52-card permutation with `top` forced to the front.
fn shoe_with(top: &[Card]) -> Vec<Card> {
    let mut out: Vec<Card> = top.to_vec();
    for c in canonical_deck() {
        if !top.contains(&c) {
            out.push(c);
        }
    }
    out
}

const SALT: [u8; 32] = [7u8; 32];
const SALT2: [u8; 32] = [42u8; 32];

// ------------------------------------------------------------------ deck rules

#[test]
fn deck_rules() {
    assert!(is_legal_deck(&canonical_deck()));
    assert_eq!(hand_value(&[card("K", "C"), card("Q", "D")]).total, 20);

    let soft17 = hand_value(&[card("A", "C"), card("6", "D")]);
    assert!(soft17.total == 17 && soft17.soft);

    let demoted = hand_value(&[card("A", "C"), card("6", "D"), card("10", "H")]);
    assert!(demoted.total == 17 && !demoted.soft);

    assert_eq!(
        hand_value(&[card("A", "C"), card("A", "D"), card("9", "H")]).total,
        21
    );
    assert!(hand_value(&[card("10", "C"), card("10", "D"), card("5", "H")]).bust);

    assert!(is_blackjack(&[card("A", "C"), card("K", "D")]));
    assert!(!is_blackjack(&[card("A", "C"), card("5", "D"), card("5", "H")]));

    assert!(dealer_must_hit(&[card("10", "C"), card("6", "D")]));
    assert!(!dealer_must_hit(&[card("10", "C"), card("7", "D")]));
    assert!(!dealer_must_hit(&[card("A", "C"), card("6", "D")])); // soft 17
}

#[test]
fn settlement_vectors() {
    let bet = 10;
    assert_eq!(
        settle_round(&[card("A", "C"), card("K", "D")], &[card("9", "C"), card("7", "D")], bet).delta,
        15
    );
    assert_eq!(
        settle_round(&[card("A", "C"), card("K", "D")], &[card("A", "S"), card("Q", "H")], bet).delta,
        0
    );
    assert_eq!(
        settle_round(&[card("K", "C"), card("Q", "D")], &[card("10", "C"), card("7", "D")], bet).delta,
        10
    );
    assert_eq!(
        settle_round(&[card("10", "C"), card("7", "D")], &[card("K", "C"), card("Q", "D")], bet).delta,
        -10
    );
    assert_eq!(
        settle_round(&[card("10", "C"), card("9", "D")], &[card("J", "C"), card("9", "H")], bet).delta,
        0
    );
    // player bust loses even if the dealer would also bust
    assert_eq!(
        settle_round(
            &[card("10", "C"), card("6", "D"), card("9", "H")],
            &[card("10", "S"), card("6", "H"), card("9", "C")],
            bet
        )
        .delta,
        -10
    );
    assert_eq!(
        settle_round(
            &[card("10", "C"), card("8", "D")],
            &[card("10", "S"), card("6", "H"), card("9", "C")],
            bet
        )
        .delta,
        10
    );
    // a doubled loss costs twice
    assert_eq!(
        settle_round(&[card("10", "C"), card("7", "D")], &[card("K", "C"), card("Q", "D")], bet * 2)
            .delta,
        -20
    );
}

// ------------------------------------------------------------ shoe commitment

#[test]
fn commitment() {
    let shoe = shoe_with(&[card("10", "C"), card("9", "D"), card("K", "C"), card("8", "D")]);
    let layers = build_layers(&shoe, &SALT);
    let root = shoe_root(&shoe, &SALT);

    assert_eq!(root, *layers.last().unwrap().first().unwrap());
    assert_ne!(shoe_root(&shoe, &SALT2), root, "a different salt, a different root");

    for &i in &[0u16, 1, 2, 3, 17, 51] {
        let p = card_proof(&layers, &SALT, i);
        assert!(
            verify_card_proof(&root, i, &shoe[i as usize], &p),
            "proof for index {i} verifies"
        );
    }

    let p0 = card_proof(&layers, &SALT, 0);
    assert!(!verify_card_proof(&root, 0, &card("A", "S"), &p0), "wrong card fails");
    assert!(!verify_card_proof(&root, 1, &shoe[0], &p0), "wrong index fails");

    let mut mangled = p0.clone();
    mangled.path.remove(0);
    mangled.path.push([0u8; 32]);
    assert!(!verify_card_proof(&root, 0, &shoe[0], &mangled), "mangled path fails");

    let bad_salt = CardProof {
        card_salt: [0u8; 16],
        path: p0.path.clone(),
    };
    assert!(!verify_card_proof(&root, 0, &shoe[0], &bad_salt), "bad salt fails");

    assert!(reveal_matches_root(&shoe, &SALT, &root));
    assert!(!reveal_matches_root(&shoe, &SALT2, &root));
}

// ----------------------------------------------------------------- replay


#[test]
fn deal_order_is_a_permutation_bound_to_both_seats() {
    use blackjack_core::deal_order;
    let order = deal_order(&[1; 32], &[2; 32]);
    let mut sorted = order.clone();
    sorted.sort_unstable();
    assert_eq!(sorted, (0..52).collect::<Vec<u16>>());
    assert_eq!(order, deal_order(&[1; 32], &[2; 32]), "deterministic");
    assert_ne!(order, deal_order(&[1; 32], &[3; 32]), "depends on the player");
    assert_ne!(order, deal_order(&[3; 32], &[2; 32]), "depends on the dealer");
}

/// A dealer that seals a stacked deck gains nothing: over many player seeds,
/// each sealed index is dealt first about equally often, and neighbours in the
/// sealed deck do not stay neighbours (which a plain cut would preserve).
#[test]
fn deal_order_defeats_a_stacked_deck() {
    use blackjack_core::deal_order;
    const N: u32 = 20_800; // 400 expected per index
    let mut first = [0u32; 52];
    let mut adjacent = 0u32;
    for n in 0..N {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&n.to_be_bytes());
        let o = deal_order(&[7; 32], &seed);
        first[o[0] as usize] += 1;
        adjacent += u32::from((o[0] + 1) % 52 == o[1]);
    }
    assert!(first.iter().all(|&c| (280..=520).contains(&c)), "{first:?}");
    // Uniform gives 1 in 51 (~408); a cut gives every single time.
    assert!((280..=540).contains(&adjacent), "{adjacent}");
}


use blackjack_core::PlayerAction::{Double, Hit, Stand};
use blackjack_core::{dealer_defaults, hole_seq, play, seq_of, settle_hand, Next, Round, LANE};

/// Lay out cards by lane: each player's, then the dealer's.
fn lanes(list: &[&[&str]]) -> BTreeMap<u16, Card> {
    let suits = ["C", "D", "H", "S"];
    let mut out = BTreeMap::new();
    for (lane, ranks) in list.iter().enumerate() {
        for (k, r) in ranks.iter().enumerate() {
            out.insert(seq_of(lane, k), card(r, suits[(lane + k) % 4]));
        }
    }
    out
}

/// (seq, face up) of everything the dealer owes.
fn owed(r: &Round) -> Vec<(u16, bool)> {
    r.owed.iter().map(|o| (o.seq, o.face_up)).collect()
}

#[test]
fn one_player_round_runs_to_the_end() {
    let hole = hole_seq(1);
    let at = |c: &[&[&str]], hole, acts: &[_]| play(&lanes(c), hole, &[acts.to_vec()]);
    let r = at(&[&[], &[]], false, &[]);
    assert_eq!(owed(&r), [(0, true), (8, true), (1, true), (hole, false)]);
    let r = at(&[&["5", "6"], &["10"]], false, &[]);
    assert_eq!((owed(&r), r.hands[0].next), (vec![(hole, false)], Next::Card));
    let r = at(&[&["5", "6"], &["10"]], true, &[]);
    assert_eq!((owed(&r), r.hands[0].next), (vec![], Next::Decide));
    assert_eq!(owed(&at(&[&["5", "6"], &["10"]], true, &[Hit])), [(2, true)]);
    assert_eq!(owed(&at(&[&["5", "6"], &["10"]], true, &[Stand])), [(hole, true)]);
    let r = at(&[&["5", "6"], &["10", "6"]], true, &[Stand]);
    assert_eq!(owed(&r), [(seq_of(1, 2), true)]);

    let r = at(&[&["5", "6"], &["10", "6", "9"]], true, &[Stand]);
    assert!(r.played_out());
    let s = settle_hand(&r, 0, 10);
    assert_eq!((s.outcome, s.delta), (Outcome::DealerBust, 10));
}

#[test]
fn several_players_share_one_dealer_hand() {
    let table: [&[&str]; 4] = [&["10", "9"], &["5", "6"], &["A", "K"], &["10"]];
    let r = play(&lanes(&table), true, &[vec![], vec![Double], vec![]]);
    // B need not wait for A; C's natural is never asked for a move.
    assert_eq!(owed(&r), [(seq_of(1, 2), true)]);
    let next: Vec<_> = r.hands.iter().map(|h| h.next).collect();
    assert_eq!(next, [Next::Decide, Next::Card, Next::Done]);

    let table: [&[&str]; 4] = [&["10", "9"], &["5", "6", "10"], &["A", "K"], &["10", "7"]];
    let r = play(&lanes(&table), true, &[vec![Stand], vec![Double], vec![]]);
    assert!(r.played_out());
    let results: Vec<_> =
        (0..3).map(|i| settle_hand(&r, i, 10)).map(|s| (s.outcome, s.delta)).collect();
    assert_eq!(
        results,
        [
            (Outcome::PlayerWin, 10),
            (Outcome::PlayerWin, 20),
            (Outcome::PlayerBlackjack, 15)
        ]
    );
}

/// The reason for lanes: whatever A does, B's and the dealer's cards are the same.
#[test]
fn one_players_choices_never_change_anyone_elses_cards() {
    let deck = blackjack_core::shuffle_with_seed(&[4; 32]);
    let finish = |a: &[blackjack_core::PlayerAction]| {
        let acts = [a.to_vec(), vec![Hit, Stand]];
        let (mut up, mut hole) = (BTreeMap::new(), false);
        loop {
            let r = play(&up, hole, &acts);
            let Some(o) = r.owed.first() else { break r };
            hole = true;
            if o.face_up {
                up.insert(o.seq, deck[o.seq as usize]);
            }
        }
    };
    let (quiet, busy) = (finish(&[Stand]), finish(&[Hit, Hit, Hit, Stand]));
    assert_ne!(quiet.hands[0].cards, busy.hands[0].cards);
    assert_eq!(quiet.hands[1].cards, busy.hands[1].cards);
    let shown = quiet.dealer.len().min(busy.dealer.len());
    assert_eq!(quiet.dealer[..shown], busy.dealer[..shown]);
}

#[test]
fn a_player_ends_at_21_and_cannot_act_on() {
    // 5+6, hits a 10 for 21: no stand needed, and a stray hit draws nothing.
    let r = play(&lanes(&[&["5", "6", "10"], &["10", "8"]]), true, &[vec![Hit, Hit]]);
    assert_eq!((r.played_out(), r.hands[0].used), (true, 1));
    // A double after hitting is an ordinary hit: one stake, one card.
    let r = play(&lanes(&[&["2", "3", "4", "5"], &["10", "8"]]), true, &[vec![Hit, Double, Stand]]);
    assert_eq!((r.hands[0].doubled, r.hands[0].cards.len()), (false, 4));
}

#[test]
fn dealer_does_not_draw_once_every_hand_is_decided() {
    let r = play(&lanes(&[&["10", "6", "10"], &["5", "7"]]), true, &[vec![Hit]]);
    assert_eq!((r.played_out(), r.dealer.len()), (true, 2));
    assert_eq!(settle_hand(&r, 0, 10).delta, -10);
}

#[test]
fn an_unasked_card_is_the_dealers_fault_and_costs_them() {
    let early = play(&lanes(&[&["5", "6", "2"], &["10"]]), true, &[vec![]]);
    assert!(early.fault, "card before the player asked");
    let late = play(&lanes(&[&["5", "6"], &["10", "8", "2"]]), true, &[vec![Stand]]);
    assert!(late.fault && !late.played_out(), "drew on a standing 18");
    let beyond = play(&lanes(&[&["5", "6"], &["10"], &["2"]]), true, &[vec![]]);
    assert!(beyond.fault, "card in nobody's lane");
    assert_eq!(dealer_defaults(&late, 0, 10).delta, 10);
    let doubled = play(&lanes(&[&["5", "6"], &["10"]]), true, &[vec![Double]]);
    assert_eq!(dealer_defaults(&doubled, 0, 10).delta, 20);
    let natural = play(&lanes(&[&["A", "K"], &["10"]]), true, &[vec![]]);
    assert_eq!(dealer_defaults(&natural, 0, 10).delta, 15);
}

/// Whatever the cards and however everyone plays, a full table finishes inside
/// one deck and every bet settles.
#[test]
fn full_tables_always_finish_within_the_deck() {
    assert!(6 * LANE <= 52);
    for n in 0..3000u32 {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&n.to_be_bytes());
        let deck = blackjack_core::shuffle_with_seed(&seed);
        let (mut up, mut hole, mut acts) = (BTreeMap::new(), false, vec![vec![]; 5]);
        let r = loop {
            let r = play(&up, hole, &acts);
            assert!(!r.fault, "honest dealer at fault");
            if let Some(o) = r.owed.first() {
                hole |= !o.face_up;
                if o.face_up {
                    up.insert(o.seq, deck[o.seq as usize]);
                }
            } else if let Some(i) = r.hands.iter().position(|h| h.next == Next::Decide) {
                let act = [Hit, Double, Stand][(n as usize + i + acts[i].len()) % 3];
                acts[i].push(act);
            } else {
                break r;
            }
        };
        assert!(r.played_out());
        for i in 0..5 {
            settle_hand(&r, i, 10);
        }
    }
}
