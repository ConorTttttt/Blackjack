//! Entries held back and published late: none of it can change a round the rest
//! of the table has already seen.

use coup_core::{Game, Side};
use coup_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const LIMIT: u32 = 15;

async fn publish_late(t: &Table, who: usize, entry: ActionHash) {
    t.cheat(who, "raw_link", (ROUND, entry)).await.unwrap();
    t.sync().await;
}

fn results(v: &RoundView) -> Vec<Option<i64>> {
    v.seats.iter().map(|s| s.delta).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spare_entry_published_later_changes_nothing() {
    let t = Table::seated(CHEAT_DNA, Game::ThreeCardPoker, 1, 3600).await;
    t.drive_dealer().await;
    t.bet(1, Side::Ante).await;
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
    let show = t.held().await.shows[0].clone();
    let decision = |play| Decision { round: ROUND, show: show.clone(), play };
    let fold = t.cheat(1, "held_decision", decision(false)).await.unwrap();
    t.cheat(1, "raw_decision", decision(true)).await.unwrap();
    t.sync().await;
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!(v.phase, "settled");
    for (who, entry) in [(1, fold), (1, seed), (DEALER, open)] {
        publish_late(&t, who, entry).await;
        for i in 0..2 {
            let now = t.view(i).await;
            assert_eq!((now.phase.as_str(), results(&now)), ("settled", results(&v)));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_cannot_run_down_a_players_time_in_secret() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 1, LIMIT).await;
    t.drive_dealer().await;
    t.bet(1, Side::Player).await;
    let h = t.held().await;
    let open = RoundOpen { round: ROUND, commit: h.commits[0].clone(), bets: h.bets };
    let open = t.cheat(DEALER, "held_open", open).await.unwrap();
    wait_secs(LIMIT + 6).await;
    publish_late(&t, DEALER, open).await;
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!(v.seats[0].delta, None, "the player was never told betting had closed: {v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_cannot_claim_over_a_seed_they_held_back() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 1, LIMIT).await;
    t.bets_in(&[Side::Player]).await;
    let h = t.held().await;
    let seed: [u8; 32] = t.peek(1, "my_secret", ()).await;
    let open = h.opens[0].clone();
    let seed = SeedReveal { round: ROUND, open: open.clone(), bet: h.bets[0].clone(), seed };
    let seed = t.cheat(1, "held_seed", seed).await.unwrap();
    wait_secs(LIMIT + 2).await;
    let claim = Claim { round: ROUND, open, reveals: vec![seed], show: None, decisions: vec![] };
    t.cheat(1, "raw_claim", claim).await.unwrap();
    t.sync().await;
    for i in 0..2 {
        assert_eq!(t.view(i).await.phase, "shuffling");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn flooding_a_round_does_not_stop_the_others_collecting() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 2, LIMIT).await;
    t.bets_in(&[Side::Player, Side::Banker]).await;
    t.open_seed(1).await;
    t.open_seed(2).await;
    // Player 2 is in league with a dealer who will not deal.
    let seed = t.peek::<_, Vec<ActionHash>>(2, "my_seeds", ()).await.remove(0);
    for _ in 0..40 {
        t.cheat(2, "raw_link", (ROUND, seed.clone())).await.unwrap();
    }
    wait_secs(LIMIT + 2).await;
    t.sync().await;
    assert!(t.view(1).await.can_claim);
    let _: ActionHash = t.call(1, "claim_default", ROUND).await.unwrap();
    t.sync().await;
    for i in 0..3 {
        let v = t.view(i).await;
        assert_eq!((v.phase.as_str(), v.seats[0].delta), ("settled", Some(i64::from(BET))));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn entries_beyond_a_seats_share_do_not_count() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 2, LIMIT).await;
    t.bets_in(&[Side::Player, Side::Banker]).await;
    t.open_seed(1).await;
    let bet = t.held().await.bets;
    let mut buried = false;
    for b in bet {
        // Only its author may link a bet.
        while t.cheat(2, "raw_link", (ROUND, b.clone())).await.is_ok() {
            if t.peek::<_, usize>(2, "links_by_me", ROUND).await >= 40 {
                buried = true;
                break;
            }
        }
    }
    assert!(buried);
    // Too late: their share of the round is used up, and nobody waits for more.
    t.call::<_, bool>(2, "player_advance", ROUND).await.unwrap();
    wait_secs(LIMIT + 6).await;
    t.sync().await;
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!((v.phase.as_str(), v.seats[1].delta), ("settled", Some(-i64::from(BET))));
    assert!(v.coup.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_crowd_the_lobby() {
    let lobby = Table::lobby(HONEST_DNA, 3).await;
    let offer = Offer { game: Game::Baccarat, max_players: 2, move_timeout_secs: 600 };
    let mine: ActionHash = lobby.call(DEALER, "post_offer", &offer).await.unwrap();
    for _ in 0..55 {
        let _: ActionHash = lobby.call(1, "post_offer", &offer).await.unwrap();
    }
    lobby.sync().await;
    let _: ActionHash = lobby.call(2, "accept_offer", &mine).await.unwrap();
    for _ in 0..55 {
        let _: ActionHash = lobby.call(1, "accept_offer", &mine).await.unwrap();
    }
    lobby.sync().await;
    #[derive(serde::Deserialize, Debug)]
    struct Listed {
        hash: ActionHash,
        waiting: u8,
    }
    let found: Vec<Listed> = lobby.call(2, "open_offers", 3600u32).await.unwrap();
    assert_eq!(found.len(), 4, "one real offer and no more than three from the other");
    let real = found.iter().find(|o| o.hash == mine).expect("still listed");
    assert_eq!(real.waiting, 2);
}
