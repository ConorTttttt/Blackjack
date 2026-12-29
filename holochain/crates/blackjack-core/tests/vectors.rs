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
use blackjack_core::rules::{replay, HandPhase, PlayerAction, Replay, RuleViolation};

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

fn transcript(cards: &[(u16, Card)]) -> BTreeMap<u16, Card> {
    cards.iter().copied().collect()
}

#[test]
fn replay_honest_player_win() {
    // player 10 + K = 20; dealer 9 up + 8 hole = 17, stands.
    let face_up = transcript(&[
        (0, card("10", "C")),
        (1, card("9", "D")),
        (2, card("K", "C")),
        (3, card("8", "D")),
    ]);
    match replay(20, &face_up, &[PlayerAction::Stand]) {
        Replay::Settled { settlement, doubled, .. } => {
            assert_eq!(settlement.outcome, Outcome::PlayerWin);
            assert_eq!(settlement.delta, 20);
            assert!(!doubled);
        }
        other => panic!("expected settled, got {other:?}"),
    }
}

#[test]
fn replay_waits_on_player() {
    let face_up = transcript(&[
        (0, card("5", "C")),
        (1, card("9", "D")),
        (2, card("6", "C")),
        (3, card("8", "D")),
    ]);
    match replay(10, &face_up, &[]) {
        Replay::InProgress { phase, .. } => assert_eq!(phase, HandPhase::PlayerTurn),
        other => panic!("expected in-progress player turn, got {other:?}"),
    }
}

#[test]
fn replay_double_costs_twice() {
    // player 6 + 5 = 11, doubles into a 10 for 21; dealer 10 + 9 = 19.
    let face_up = transcript(&[
        (0, card("6", "C")),
        (1, card("10", "D")),
        (2, card("5", "C")),
        (3, card("9", "D")),
        (4, card("10", "H")),
    ]);
    match replay(10, &face_up, &[PlayerAction::Double]) {
        Replay::Settled { settlement, doubled, .. } => {
            assert!(doubled);
            assert_eq!(settlement.outcome, Outcome::PlayerWin);
            assert_eq!(settlement.delta, 20, "doubled win pays 2x");
        }
        other => panic!("expected settled, got {other:?}"),
    }
}

#[test]
fn replay_rejects_double_after_hit() {
    let face_up = transcript(&[
        (0, card("5", "C")),
        (1, card("10", "D")),
        (2, card("4", "C")),
        (3, card("9", "D")),
        (4, card("2", "H")),
        (5, card("3", "S")),
    ]);
    assert_eq!(
        replay(10, &face_up, &[PlayerAction::Hit, PlayerAction::Double]),
        Replay::Illegal(RuleViolation::DoubleNotOnFirstTwo)
    );
}

#[test]
fn replay_catches_dealer_drawing_on_a_standing_hand() {
    // dealer 10 up + 8 hole = 18; a 5th card at seq 4 is an illegal draw.
    let face_up = transcript(&[
        (0, card("9", "C")),
        (1, card("10", "D")),
        (2, card("9", "S")),
        (3, card("8", "H")),
        (4, card("5", "C")),
    ]);
    assert_eq!(
        replay(20, &face_up, &[PlayerAction::Stand]),
        Replay::Illegal(RuleViolation::DealerDrewOnStandingHand)
    );
}

#[test]
fn replay_player_bust_loses() {
    let face_up = transcript(&[
        (0, card("10", "C")),
        (1, card("9", "D")),
        (2, card("6", "C")),
        (3, card("8", "D")),
        (4, card("10", "H")),
    ]);
    match replay(10, &face_up, &[PlayerAction::Hit]) {
        Replay::Settled { settlement, .. } => {
            assert_eq!(settlement.outcome, Outcome::PlayerBust);
            assert_eq!(settlement.delta, -10);
        }
        other => panic!("expected settled bust, got {other:?}"),
    }
}

#[test]
fn replay_blackjack_pays_three_to_two() {
    let face_up = transcript(&[
        (0, card("A", "C")),
        (1, card("9", "D")),
        (2, card("K", "C")),
        (3, card("7", "D")),
    ]);
    // Player has a natural: no actions allowed, settles immediately.
    match replay(10, &face_up, &[]) {
        Replay::Settled { settlement, .. } => {
            assert_eq!(settlement.outcome, Outcome::PlayerBlackjack);
            assert_eq!(settlement.delta, 15);
        }
        other => panic!("expected settled natural, got {other:?}"),
    }
}

#[test]
fn replay_rejects_action_after_natural() {
    let face_up = transcript(&[
        (0, card("A", "C")),
        (1, card("9", "D")),
        (2, card("K", "C")),
        (3, card("7", "D")),
    ]);
    assert_eq!(
        replay(10, &face_up, &[PlayerAction::Hit]),
        Replay::Illegal(RuleViolation::PlayerActedAfterDone)
    );
}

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
