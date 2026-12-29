//! Two agents on the `table` DNA play a hand of Blackjack end to end — with the
//! dealer driven entirely by the `dealer_advance` extern (the computer-dealer
//! brain), and `validate` running on every entry.
//!
//! The dealer's shoe is pre-committed from a fixed seed so the test can track
//! the two hands independently; `dealer_advance` then no-ops the commit step and
//! drives everything after it (opening deals, feeding the player, revealing the
//! hole, drawing to 17, the dealer's settle claim, the shoe reveal).

use holochain::prelude::*;

mod common;
use common::*;

use blackjack_core::deck::{
    deal_order, dealer_must_hit, hand_value, is_blackjack, settle_round, shuffle_with_seed, Card,
};
use blackjack_core::merkle::shoe_root;

/// Play one hand: dealer pre-commits `seed`, player follows `decide`. Returns the
/// player's final `RoundView` and the independently-tracked hands.
async fn play_hand(
    t: &Table,
    seed: [u8; 32],
    bet_amount: u32,
    decide: impl Fn(&[Card]) -> &'static str,
) -> (RoundView, Vec<Card>, Vec<Card>) {
    let d_zome = t.dealer_cell.zome("table");
    let p_zome = t.player_cell.zome("table");
    // The dealt order: the dealer's sealed deck, scrambled by the player's seed.
    let sealed = shuffle_with_seed(&seed);
    let cut_seed = [seed[0] ^ 0x5a; 32];
    let shoe: Vec<Card> = deal_order(&shoe_root(&sealed, &seed), &cut_seed)
        .into_iter()
        .map(|i| sealed[i as usize])
        .collect();

    let commit: ActionHash = t
        .dealer()
        .call(&d_zome, "commit_shoe", CommitShoeInput { round: ROUND, seed })
        .await;
    t.sync().await;

    let bet: ActionHash = t
        .player()
        .call(
            &p_zome,
            "place_bet",
            PlaceBetInput {
                round: ROUND,
                amount: bet_amount,
                commit: commit.clone(),
                cut_seed: Some(cut_seed),
            },
        )
        .await;
    t.sync().await;

    let mut player_cards = vec![shoe[0], shoe[2]];
    let mut dealer_cards = vec![shoe[1], shoe[3]];
    let mut next_seq = 4usize;
    let mut player_step = 0u16;

    loop {
        match t.drive_dealer().await {
            DealerStep::Idle => break,
            DealerStep::WaitingOnPlayer => {
                if is_blackjack(&player_cards) || hand_value(&player_cards).bust {
                    continue; // the next drive resolves the dealer + settles
                }
                let action = decide(&player_cards);
                let _: ActionHash = t
                    .player()
                    .call(
                        &p_zome,
                        "player_move",
                        PlayerMoveInput {
                            round: ROUND,
                            step: player_step,
                            action: action.into(),
                            bet: bet.clone(),
                        },
                    )
                    .await;
                player_step += 1;
                t.sync().await;
                if action == "hit" {
                    player_cards.push(shoe[next_seq]);
                    next_seq += 1;
                }
            }
            other => panic!("drive_dealer returned {other:?}"),
        }
    }

    // Reconstruct the dealer's draws exactly as the protocol does.
    if !hand_value(&player_cards).bust && !is_blackjack(&player_cards) {
        while dealer_must_hit(&dealer_cards) {
            dealer_cards.push(shoe[next_seq]);
            next_seq += 1;
        }
    }

    // The dealer already claimed + revealed via `dealer_advance`; the player
    // still has to publish its own claim.
    let _: ActionHash = t
        .player()
        .call(
            &p_zome,
            "settle_claim",
            SettleClaimInput {
                round: ROUND,
                commit: commit.clone(),
                bet: bet.clone(),
            },
        )
        .await;
    t.sync().await;

    let view: RoundView = t.player().call(&p_zome, "get_round", ROUND).await;
    (view, player_cards, dealer_cards)
}

#[tokio::test(flavor = "multi_thread")]
async fn one_honest_hand_settles_and_audits_clean() {
    let t = Table::setup(HONEST_DNA).await;
    let seed = [
        9u8, 7, 3, 1, 4, 1, 5, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3,
        2, 7,
    ];
    let (view, player_cards, dealer_cards) =
        play_hand(&t, seed, 20, |c| if hand_value(c).total >= 17 { "stand" } else { "hit" }).await;

    assert!(view.commit_root.is_some(), "player sees the shoe commitment");
    assert_eq!(view.bet_amount, Some(20));
    assert_eq!(view.settle_claims, 2, "both seats claimed");
    assert!(!view.settle_dispute, "the two claims agree");

    let expect = settle_round(&player_cards, &dealer_cards, 20);
    let settled = view.settled.expect("both claims present and agreeing -> settled");
    assert_eq!(settled.outcome, expect.outcome, "outcome matches independent settle_round");
    assert_eq!(settled.delta, expect.delta);
    assert_eq!(settled.player_total, expect.player_total);
    assert_eq!(settled.dealer_total, expect.dealer_total);
    assert!(view.shoe_revealed, "shoe revealed and audit clean");

    assert_eq!(view.player_cards, player_cards, "view player hand matches transcript");
    assert_eq!(view.dealer_cards, dealer_cards, "view dealer hand matches transcript");
}

#[tokio::test(flavor = "multi_thread")]
async fn bot_plays_a_hand_with_a_strategy_player() {
    let t = Table::setup(HONEST_DNA).await;
    let seed = [
        2u8, 4, 8, 16, 32, 64, 128, 1, 3, 5, 7, 9, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53,
        59, 61, 67, 71, 73, 79, 83, 89,
    ];
    let (view, player_cards, dealer_cards) =
        play_hand(&t, seed, 50, |c| if hand_value(c).total < 17 { "hit" } else { "stand" }).await;

    assert_eq!(view.settle_claims, 2);
    assert!(!view.settle_dispute);
    let expect = settle_round(&player_cards, &dealer_cards, 50);
    let settled = view.settled.expect("settled");
    assert_eq!(settled.outcome, expect.outcome);
    assert_eq!(settled.delta, expect.delta);
    assert!(view.shoe_revealed);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_agents_share_a_private_game() {
    // Both agents clone `table` with seed "GAME-XYZ" — a network of their own.
    let t = Table::setup_game("GAME-XYZ").await;
    let seed = [
        5u8, 1, 9, 2, 6, 5, 3, 5, 8, 9, 7, 9, 3, 2, 3, 8, 4, 6, 2, 6, 4, 3, 3, 8, 3, 2, 7, 9, 5, 0,
        2, 8,
    ];
    let (view, player_cards, dealer_cards) =
        play_hand(&t, seed, 30, |c| if hand_value(c).total < 17 { "hit" } else { "stand" }).await;

    assert_eq!(view.settle_claims, 2, "both cloned cells reached the same DHT");
    assert!(!view.settle_dispute);
    let expect = settle_round(&player_cards, &dealer_cards, 30);
    assert_eq!(view.settled.expect("settled").outcome, expect.outcome);
    assert!(view.shoe_revealed);
}
