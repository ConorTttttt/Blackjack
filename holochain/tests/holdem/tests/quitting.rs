use holdem_core::hand::{Action::*, Street};
use holdem_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const LIMIT: u32 = 25;
/// `LIMIT`, and the patience the app adds to it.
const GONE: u32 = LIMIT + 6;

#[tokio::test(flavor = "multi_thread")]
async fn walking_out_costs_the_bets_and_the_pot_again() {
    let t = Table::seated(HONEST_DNA, 3, LIMIT).await;
    t.drive_all(0).await;
    let _: ActionHash = t.call(0, "act", ActInput { round: 0, action: RaiseTo(100) }).await.unwrap();
    t.sync().await;
    // It is up to the second player, whose app is closed.
    t.drive(&[0, 2], 0).await;
    assert_eq!(t.view(0, 0).await.to_act, Some(1), "they have until the limit");
    wait_secs(GONE).await;
    t.drive(&[0, 2], 0).await;
    for i in 0..3 {
        let v = t.view(i, 0).await;
        assert_eq!((v.phase.as_str(), v.deltas()), ("settled", vec![60, -120, 60]), "{v:?}");
        assert_eq!(v.seats.iter().map(|s| s.quit).collect::<Vec<_>>(), [false, true, false]);
    }
    // The next hand goes on without them.
    wait_secs(1).await;
    t.drive(&[0, 2], 1).await;
    let v = t.view(0, 1).await;
    if v.phase == "waiting" {
        wait_secs(20).await;
        t.drive(&[0, 2], 1).await;
    }
    let v = t.view(0, 1).await;
    assert_eq!((v.seats[1].in_hand, v.seats[1].stack, v.button), (false, 880, Some(2)), "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_player_is_folded_rather_than_fined() {
    let t = Table::seated(HONEST_DNA, 2, LIMIT).await;
    t.drive_all(0).await;
    assert_eq!(t.view(0, 0).await.to_act, Some(0));
    wait_secs(LIMIT / 2 + 1).await;
    t.drive_all(0).await;
    let v = t.view(1, 0).await;
    assert_eq!((v.phase.as_str(), v.deltas(), v.seats[0].folded), ("settled", vec![-5, 5], true));
    assert!(!v.seats[0].quit);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_who_never_shuffles_is_left_behind() {
    let t = Table::seated(HONEST_DNA, 2, LIMIT).await;
    for i in [0, 1] {
        t.advance(i, 0).await;
    }
    t.sync().await;
    t.drive(&[0], 0).await;
    let v = t.view(0, 0).await;
    assert_eq!((v.phase.as_str(), v.seats[1].owing), ("shuffling", true));
    wait_secs(GONE).await;
    t.drive(&[0], 0).await;
    let v = t.view(1, 0).await;
    assert_eq!((v.phase.as_str(), v.deltas()), ("settled", vec![25, -25]), "{v:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn nobody_is_robbed_by_a_false_claim_that_they_left() {
    let t = Table::seated(CHEAT_DNA, 2, LIMIT).await;
    t.drive_all(0).await;
    t.play_along(0, Some(Street::Flop)).await;
    let before = t.held().await;
    let last = before.moves.last().unwrap();
    let at = Point {
        deck: before.shuffles[1].0.clone(),
        after: Some(last.0.clone()),
        shares: before.boards.iter().map(|b| b.0.clone()).collect(),
    };
    // The second player bets in good time. The host says they never did.
    let _: ActionHash = t.call(1, "act", ActInput { round: 0, action: RaiseTo(200) }).await.unwrap();
    t.sync().await;
    wait_secs(LIMIT + 1).await;
    let open = before.opens[0].0.clone();
    let stacks = vec![1030, 970];
    let lie = HandEnd { round: 0, open, reached: Reached::Dealt(at, vec![]), stacks };
    let lie = t.cheat(0, "raw_end", lie).await.unwrap();
    t.sync().await;
    for i in [0, 1] {
        let v = t.view(i, 0).await;
        assert_eq!((v.phase.as_str(), v.to_act), ("betting", Some(0)), "the claim counts for nothing");
    }
    // Nor will anybody join a hand that starts from it.
    let keys = [t.fresh_key(0, 1).await, t.fresh_key(1, 1).await];
    t.sync().await;
    let next = HandOpen { round: 1, prev: Some(lie), button: 1, keys: keys.to_vec() };
    t.cheat(0, "raw_open", next).await.unwrap();
    t.sync().await;
    let input = AdvanceInput { round: 1, deal_me_in: true };
    let r: Result<bool, String> = t.call(1, "advance", input).await;
    assert_eq!(r, Ok(false), "the hand before is not over");

    // The host has let their own time run out meanwhile.
    wait_secs(6).await;
    t.drive(&[1], 0).await;
    let v = t.view(1, 0).await;
    assert_eq!((v.phase.as_str(), v.seats[0].quit, v.seats[1].quit), ("settled", true, false));
    let input = AdvanceInput { round: 1, deal_me_in: true };
    refused(t.call::<_, bool>(1, "advance", input).await, "wrong chips");
}
