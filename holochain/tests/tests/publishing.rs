//! Entries held back and published late, or left out of what is claimed: none
//! of it can change a round the rest of the table has already seen.

use blackjack_core::PlayerAction::{Hit, Stand};
use holochain::prelude::*;
use table_integrity::*;

mod common;
use common::*;

const LIMIT: u32 = 20;

async fn publish_late(t: &Table, who: usize, entry: ActionHash) {
    t.cheat(who, "raw_link", (ROUND, entry)).await.unwrap();
    t.sync().await;
}

/// Everything a view says about who won what.
fn results(v: &RoundView) -> Vec<(Option<i64>, usize)> {
    v.seats.iter().map(|s| (s.delta, s.cards.len())).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spare_entry_published_later_changes_nothing() {
    let t = Table::seated(CHEAT_DNA, 1, 3600).await;
    t.drive_dealer().await;
    t.bet(1).await;
    let h = t.held().await;
    let spare = RoundOpen { round: ROUND, commit: h.commits[0].clone(), bets: h.bets.clone() };
    let open = t.cheat(DEALER, "held_open", spare).await.unwrap();
    t.drive_dealer().await;
    let h = t.held().await;
    let seed: [u8; 32] = t.peek(1, "my_secret", ()).await;
    let spare = SeedReveal { round: ROUND, open: h.opens[0].clone(), bet: h.bets[0].clone(), seed };
    let seed = t.cheat(1, "held_seed", spare).await.unwrap();
    t.open_seed(1).await;
    t.drive_dealer().await;
    let mut v = t.view(1).await;
    if v.seats[0].status == "deciding" {
        t.act(1, Stand).await;
        t.drive_dealer().await;
        v = t.view(1).await;
    }
    assert_eq!(v.phase, "settled");
    for (who, entry) in [(1, seed), (DEALER, open)] {
        publish_late(&t, who, entry).await;
        for i in 0..2 {
            let now = t.view(i).await;
            assert_eq!((now.phase.as_str(), results(&now)), ("settled", results(&v)));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_move_held_back_cannot_replace_the_one_that_was_played() {
    let t = table_with_decisions(CHEAT_DNA, 1, 3600).await;
    let start = t.held().await.starts[0].clone();
    let step = |action| PlayerMove { round: ROUND, start: start.clone(), step: 0, action };
    let stand = t.cheat(1, "held_move", step(Stand)).await.unwrap();
    t.cheat(1, "raw_move", step(Hit)).await.unwrap();
    t.sync().await;
    t.drive_dealer().await;
    let hit = t.view(1).await.seats.remove(0);
    assert!(hit.cards.len() >= 3);
    publish_late(&t, 1, stand).await;
    assert_eq!(t.view(DEALER).await.seats[0].cards, hit.cards);
    // The dealer can still finish the round.
    t.drive_dealer().await;
    if hit.status == "deciding" {
        t.act(1, Stand).await;
    }
    t.drive_dealer().await;
    assert_eq!(t.view(1).await.phase, "settled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_cannot_blame_the_dealer_for_a_card_they_asked_for() {
    let t = table_with_decisions(CHEAT_DNA, 2, LIMIT).await;
    t.act(1, Hit).await;
    t.drive_dealer().await;
    wait_secs(LIMIT + 2).await;
    let h = t.held().await;
    let claim = Settlement {
        round: ROUND,
        open: h.opens[0].clone(),
        reveals: vec![],
        evidence: Some(Evidence {
            start: h.starts[0].clone(),
            deals: h.deals,
            moves: vec![],
            timeouts: vec![],
        }),
        shoe_reveal: None,
    };
    t.cheat(1, "raw_settlement", claim).await.unwrap();
    t.sync().await;
    for i in 0..3 {
        assert_eq!(t.view(i).await.phase, "playing");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_cannot_run_down_a_players_time_in_secret() {
    let t = Table::seated(CHEAT_DNA, 1, LIMIT).await;
    t.drive_dealer().await;
    t.bet(1).await;
    let h = t.held().await;
    let open = RoundOpen { round: ROUND, commit: h.commits[0].clone(), bets: h.bets };
    let open = t.cheat(DEALER, "held_open", open).await.unwrap();
    wait_secs(LIMIT * 2 + 6).await;
    publish_late(&t, DEALER, open).await;
    t.drive_dealer().await;
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!(v.seats[0].delta, None, "the player was never told betting had closed: {v:?}");
}

/// Bury the round in links to one's own bet: only its author may link it, so
/// the other bets are refused.
async fn flood(t: &Table, who: usize) {
    let mut buried = 0;
    for bet in t.held().await.bets {
        for _ in 0..40 {
            if t.cheat(who, "raw_link", (ROUND, bet.clone())).await.is_err() {
                break;
            }
            buried += 1;
        }
    }
    assert_eq!(buried, 40);
}

#[tokio::test(flavor = "multi_thread")]
async fn flooding_a_round_does_not_stop_the_others_collecting() {
    let t = table_with_decisions(CHEAT_DNA, 2, LIMIT).await;
    t.act(1, Stand).await;
    t.act(2, Stand).await;
    // Player 2 is in league with a dealer who will not finish.
    flood(&t, 2).await;
    wait_secs(LIMIT + 2).await;
    t.sync().await;
    assert!(t.view(1).await.can_claim);
    let _: ActionHash = t.call(1, "claim_default", ROUND).await.unwrap();
    t.sync().await;
    for i in 0..3 {
        let v = t.view(i).await;
        assert_eq!(v.phase, "settled");
        assert!(v.seats[0].delta >= Some(i64::from(BET)), "{v:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_beyond_a_seats_share_do_not_count() {
    let t = Table::seated(CHEAT_DNA, 2, LIMIT).await;
    t.bets_in().await;
    t.open_seed(1).await;
    flood(&t, 2).await;
    // Too late: their share of the round is used up, so this seed is not seen.
    t.open_seed(2).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    assert_eq!(t.view(1).await.phase, "shuffling");
    wait_secs(LIMIT + 6).await;
    t.drive_dealer().await;
    if t.view(1).await.seats[0].status == "deciding" {
        t.act(1, Stand).await;
        t.drive_dealer().await;
    }
    let v = t.view(1).await;
    assert_eq!((v.phase.as_str(), v.seats[1].delta), ("settled", Some(-i64::from(BET))));
}

#[tokio::test(flavor = "multi_thread")]
async fn flooding_does_not_save_a_player_who_hides_their_seed() {
    let t = Table::seated(CHEAT_DNA, 1, LIMIT).await;
    t.bets_in().await;
    flood(&t, 1).await;
    wait_secs(LIMIT * 2 + 6).await;
    t.sync().await;
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!((v.phase.as_str(), v.seats[0].delta), ("settled", Some(-i64::from(BET))));
}
