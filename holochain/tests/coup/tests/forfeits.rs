//! Going quiet: nobody can hold up the table, dodge a result, or fake it.

use coup_core::{Game, Outcome, Side};
use coup_integrity::{Claim, Deal, SealedShoe, TableProps};
use holochain::prelude::*;

mod common;
use common::*;

/// Long enough for an honest exchange under test, short enough to wait out.
const LIMIT: u32 = 15;

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_that_walks_away_pays_every_bet_as_a_win() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 2, LIMIT).await;
    t.bets_in(&[Side::Tie, Side::Banker]).await;
    t.open_seed(1).await;
    t.open_seed(2).await;
    let claim = |i| t.call::<_, ActionHash>(i, "claim_default", ROUND);
    refused(claim(1).await, "still has time");
    refused(claim(DEALER).await, "waiting on you");
    let held = t.held().await;
    let own = Claim { round: ROUND, open: held.opens[0].clone(), reveals: vec![], show: None, decisions: vec![] };
    refused(t.cheat(DEALER, "raw_claim", own).await, "cannot declare its own default");
    wait_secs(LIMIT).await;

    assert!(t.view(2).await.can_claim);
    claim(2).await.unwrap(); // either player may collect for both
    t.sync().await;
    for i in 0..3 {
        let v = t.view(i).await;
        assert_eq!((v.phase.as_str(), &v.coup), ("settled", &None));
        let got: Vec<_> = v.seats.iter().map(|s| (s.outcome, s.delta)).collect();
        let forfeit = Some(Outcome::DealerForfeit);
        assert_eq!(got, [(forfeit, Some(200)), (forfeit, Some(23))]);
    }
    assert_eq!(t.drive_dealer().await, DealerStep::Idle, "too late to deal");

    // Even a modified dealer cannot now swap in the real result.
    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let late = Deal { round: ROUND, open: held.opens[0].clone(), reveals: seats_order(&t).await, show: None, decisions: vec![], cards, salt };
    t.cheat(DEALER, "raw_deal", late).await.unwrap();
    t.sync().await;
    assert_eq!(t.view(1).await.seats[0].delta, Some(200));
}

/// The seeds in seat order; `held` lists them as gossip delivered them.
async fn seats_order(t: &Table) -> Vec<ActionHash> {
    let mut seeds = Vec::new();
    for i in 1..t.cells.len() {
        seeds.extend(t.peek::<_, Vec<ActionHash>>(i, "my_seeds", ()).await);
    }
    seeds
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_who_hides_their_seed_loses_and_the_rest_play_on() {
    let t = Table::seated(CHEAT_DNA, Game::DragonTiger, 2, LIMIT).await;
    t.bets_in(&[Side::Dragon, Side::Tie]).await;
    t.open_seed(1).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    let held = t.held().await;
    // The dealer cannot shut player 2 out early...
    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let hasty = Deal { round: ROUND, open: held.opens[0].clone(), reveals: held.seeds, show: None, decisions: vec![], cards, salt };
    refused(t.cheat(DEALER, "raw_deal", hasty).await, "still has time to reveal");
    wait_secs(LIMIT + 6).await; // the limit, plus the dealer's grace period
    // ...but need not wait forever.
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!(v.phase, "settled");
    assert!(v.coup.is_some() && v.seats[0].outcome != Some(Outcome::PlayerForfeit));
    assert_eq!(
        (v.seats[1].outcome, v.seats[1].delta),
        (Some(Outcome::PlayerForfeit), Some(-i64::from(BET)))
    );

    // Opened after all: the bet comes back, and nobody else's result moves.
    t.open_seed(2).await;
    for i in 0..3 {
        let now = t.view(i).await;
        assert_eq!((now.phase.as_str(), now.seats[1].delta), ("settled", Some(0)));
        assert_eq!(now.seats[0].delta, v.seats[0].delta);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_hide_a_seed_that_was_opened_in_time() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 2, LIMIT).await;
    t.bets_in(&[Side::Player, Side::Banker]).await;
    t.open_seed(1).await;
    let first = t.held().await;
    t.open_seed(2).await;
    let open = first.opens[0].clone();
    wait_secs(LIMIT * 2).await;

    // Player 1 claims player 2 never opened their seed. Valid on its face, but
    // everyone holding that seed ignores the claim...
    let lie = Claim { round: ROUND, open: open.clone(), reveals: first.seeds.clone(), show: None, decisions: vec![] };
    t.cheat(1, "raw_claim", lie).await.unwrap();
    t.sync().await;
    for i in 0..3 {
        assert_eq!(t.view(i).await.phase, "shuffling");
    }
    // ...and a dealer doing the same only gets a dispute, never a payout.
    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let lie = Deal { round: ROUND, open, reveals: first.seeds, show: None, decisions: vec![], cards, salt };
    t.cheat(DEALER, "raw_deal", lie).await.unwrap();
    t.sync().await;
    let v = t.view(2).await;
    assert_eq!(v.phase, "disputed");
    assert!(v.seats.iter().all(|s| s.delta.is_none()));

    // It works once: nobody bets with that dealer here again.
    let _: DealerStep = t.call(DEALER, "dealer_advance", ROUND + 1).await.unwrap();
    t.sync().await;
    for i in [1, 2] {
        let again = PlaceBetInput { round: ROUND + 1, stakes: vec![on(Side::Player)] };
        refused(t.call::<_, ActionHash>(i, "place_bet", again).await, "is disputed");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn only_seated_agents_can_join_and_only_tables_deal() {
    let mut lobby = Table::lobby(CHEAT_DNA, 2).await;
    let (host, me) = (lobby.key(0), lobby.key(1));
    let someone = AgentPubKey::from_raw_32(vec![0xdb; 32]).to_string();
    let props = |players: &[&String], move_timeout_secs| TableProps {
        game: Game::Baccarat,
        dealer: host.clone(),
        players: players.iter().map(|p| p.to_string()).collect(),
        move_timeout_secs,
    };
    for (props, why) in [
        (props(&[&someone], 60), "seated at this table"),
        (props(&[&me, &me], 60), "two seats"),
        (props(&[&me, &host], 60), "two seats"),
        (props(&[], 60), "one to five"),
        (props(&[&me], u32::MAX), "out of range"),
    ] {
        refused(lobby.clone_table(1, why, &props).await.map(|_| ()), why);
    }
    let shoe = coup_integrity::ShoeCommit { round: ROUND, merkle_root: [0; 32], deck_count: 52 };
    refused(lobby.cheat(1, "raw_commit", shoe).await, "no cards are dealt in the lobby");
}
