//! Going quiet: nobody can hold up the table, dodge a result, or fake it.

use blackjack_core::deck::{settle_round, Outcome};
use blackjack_core::PlayerAction::{Hit, Stand};
use holochain::prelude::*;
use table_integrity::{Evidence, Settlement, TableProps, Timeout};

mod common;
use common::*;

/// Long enough for an honest exchange under test, short enough to wait out.
const LIMIT: u32 = 20;
/// The limit, plus the dealer's grace period.
const TOO_LONG: u32 = LIMIT + 6;

#[tokio::test(flavor = "multi_thread")]
async fn a_silent_player_stands_and_the_rest_play_on() {
    let t = table_with_decisions(HONEST_DNA, 2, LIMIT).await;
    t.act(1, Stand).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    wait_secs(TOO_LONG).await;
    t.drive_dealer().await;

    let v = t.view(1).await;
    assert_eq!(v.phase, "settled");
    assert_eq!((v.seats[0].timed_out, v.seats[1].timed_out), (false, true));
    for seat in &v.seats {
        let real = settle_round(&seat.cards, &v.dealer_cards, BET);
        assert_eq!(seat.delta, Some(real.delta), "the real result, not a penalty");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_that_walks_away_pays_everyone() {
    let t = table_with_decisions(HONEST_DNA, 2, LIMIT).await;
    let claim = |i| t.call::<_, ActionHash>(i, "claim_default", ROUND);
    refused(claim(1).await, "waiting on a player");
    t.act(1, Hit).await;
    refused(claim(1).await, "still has time");
    refused(claim(DEALER).await, "waiting on you");
    wait_secs(LIMIT).await;

    assert!(t.view(2).await.can_claim);
    claim(2).await.unwrap(); // either player may collect for both
    t.sync().await;
    for i in 0..3 {
        let v = t.view(i).await;
        assert_eq!(v.phase, "settled");
        for seat in &v.seats {
            assert_eq!(
                (seat.outcome, seat.delta),
                (Some(Outcome::DealerForfeit), Some(i64::from(BET)))
            );
        }
    }
    assert_eq!(t.drive_dealer().await, DealerStep::Idle, "too late to play on");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_who_hides_their_seed_loses_and_the_rest_play_on() {
    let t = Table::seated(CHEAT_DNA, 2, LIMIT).await;
    t.bets_in().await;
    t.open_seed(1).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    let held = t.held().await;
    // The dealer cannot shut player 2 out early...
    let hasty = table_integrity::RoundStart {
        round: ROUND,
        open: held.opens[0].clone(),
        reveals: held.seeds,
    };
    refused(t.cheat(DEALER, "raw_start", hasty).await, "still has time to reveal");
    wait_secs(TOO_LONG).await;
    // ...but need not wait forever.
    t.drive_dealer().await;
    let v = t.view(1).await;
    assert_eq!((v.seats[0].cards.len(), v.seats[1].cards.len()), (2, 0));
    if v.seats[0].status == "deciding" {
        t.act(1, Stand).await;
        t.drive_dealer().await;
    }
    let v = t.view(1).await;
    assert_eq!(v.phase, "settled");
    assert_eq!(v.seats[1].outcome, Some(Outcome::PlayerForfeit));
    assert_eq!(v.seats[1].delta, Some(-i64::from(BET)));

    // Opened after all: the bet comes back, and nobody else's result moves.
    t.open_seed(2).await;
    for i in 0..3 {
        let now = t.view(i).await;
        assert_eq!((now.phase.as_str(), now.seats[1].delta), ("settled", Some(0)));
        assert_eq!(now.seats[0].delta, v.seats[0].delta);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_can_hide_the_other_sides_moves() {
    let t = table_with_decisions(CHEAT_DNA, 1, LIMIT).await;
    let before = t.held().await;
    let evidence = Evidence {
        start: before.starts[0].clone(),
        deals: before.deals.clone(),
        moves: vec![],
        timeouts: vec![],
    };

    // The player claims the dealer never dealt the hole card.
    let mut fewer = evidence.clone();
    fewer.deals.pop();
    t.act(1, Stand).await;
    wait_secs(LIMIT).await;
    let lie = Settlement {
        round: ROUND,
        open: before.opens[0].clone(),
        reveals: vec![],
        evidence: Some(fewer),
        shoe_reveal: None,
    };
    t.cheat(1, "raw_settlement", lie).await.unwrap();
    t.sync().await;
    // Everyone holds that card, and the player's own move, so nothing changes.
    assert_eq!(t.view(DEALER).await.phase, "playing");

    // The dealer claims the player never answered. First with a made-up
    // deadline, then the right one: valid on its face, but the player's app
    // holds the move and knows better.
    let timeout = |deadline| Timeout {
        round: ROUND,
        hand: 0,
        step: 0,
        deadline,
        evidence: evidence.clone(),
    };
    refused(
        t.cheat(DEALER, "raw_timeout", timeout(Timestamp::from_micros(0))).await,
        "wrong deadline",
    );
    let deadline: Timestamp = t.peek(DEALER, "hand_deadline", evidence.clone()).await;
    t.cheat(DEALER, "raw_timeout", timeout(deadline)).await.unwrap();
    t.sync().await;
    assert_eq!(t.view(1).await.phase, "disputed");

    // It works once: nobody bets with that dealer here again.
    let _: DealerStep = t.call(DEALER, "dealer_advance", ROUND + 1).await.unwrap();
    t.sync().await;
    let again = PlaceBetInput { round: ROUND + 1, amount: BET };
    refused(t.call::<_, ActionHash>(1, "place_bet", again).await, "is disputed");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_seated_agents_can_join_and_only_tables_deal() {
    let mut lobby = Table::lobby(CHEAT_DNA, 2).await;
    let (host, me) = (lobby.key(0), lobby.key(1));
    let someone = AgentPubKey::from_raw_32(vec![0xdb; 32]).to_string();
    let props = |players: &[&String], move_timeout_secs| TableProps {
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
    let shoe = table_integrity::ShoeCommit { round: ROUND, merkle_root: [0; 32], deck_count: 52 };
    refused(lobby.cheat(1, "raw_commit", shoe).await, "no cards are dealt in the lobby");
}
