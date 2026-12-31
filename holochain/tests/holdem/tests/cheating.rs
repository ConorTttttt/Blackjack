//! Every rule, broken by a player with a modified app. Peers refuse the entry.

use holdem_core::hand::{Action::*, Street};
use holdem_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const SLOW: u32 = 3600;

#[tokio::test(flavor = "multi_thread")]
async fn a_hand_cannot_be_rigged_before_the_cards_are_out() {
    let t = Table::seated(CHEAT_DNA, 3, SLOW).await;

    // Keys: only your own, only for this hand.
    let mine = t.fresh_key(2, 0).await;
    t.sync().await;
    let HandKey { key, .. } = t.peek(2, "read_key", &mine).await;
    refused(t.cheat(1, "raw_key", HandKey { round: 0, key }).await, "not yours");
    refused(t.cheat(2, "raw_key", HandKey { round: 1, key }).await, "not yours");

    let (a, b) = (t.fresh_key(0, 0).await, t.fresh_key(1, 0).await);
    let later = t.fresh_key(1, 1).await;
    t.sync().await;
    let open = |keys: &[&ActionHash], button| HandOpen {
        round: 0,
        prev: None,
        button,
        keys: keys.iter().map(|k| (*k).clone()).collect(),
    };
    let good = open(&[&a, &b, &mine], 0);
    refused(t.cheat(1, "raw_open", good.clone()).await, "only the host");
    refused(t.cheat(0, "raw_open", open(&[&b, &a], 0)).await, "in seat order");
    refused(t.cheat(0, "raw_open", open(&[&a, &a], 0)).await, "in seat order");
    refused(t.cheat(0, "raw_open", open(&[&a], 0)).await, "takes two");
    refused(t.cheat(0, "raw_open", open(&[&a, &b, &mine], 2)).await, "button");
    refused(t.cheat(0, "raw_open", open(&[&a, &later], 0)).await, "different hand");
    refused(t.cheat(0, "raw_open", HandOpen { round: 1, ..good }).await, "different hand");

    // The app opens the hand and takes the first shuffle.
    t.drive(&[0], 0).await;
    let h = t.held().await;
    let (open, first) = (h.opens[0].0.clone(), h.shuffles[0].clone());
    let again = DeckShuffle { prev: Some(first.0.clone()), ..first.1.clone() };
    refused(t.cheat(2, "raw_shuffle", again.clone()).await, "not your turn");
    refused(t.cheat(1, "raw_shuffle", again).await, "not a fair shuffle");
    refused(t.cheat(1, "raw_shuffle", first.1.clone()).await, "not your turn");
    // Nobody can call time early, or blame somebody else.
    let end = |stacks: Vec<u32>| HandEnd {
        round: 0,
        open: open.clone(),
        reached: Reached::Shuffling(Some(first.0.clone())),
        stacks,
    };
    refused(t.cheat(0, "raw_end", end(vec![1010, 980, 1010])).await, "still have time");
    refused(t.cheat(0, "raw_end", end(vec![1010, 1010, 980])).await, "do not add up");

    t.drive(&[1], 0).await;
    let h = t.held().await;
    let half = HoleShares { round: 0, deck: h.shuffles[1].0.clone(), shares: vec![] };
    refused(t.cheat(0, "raw_holes", half).await, "not fully shuffled");
    // Nor can the last one pass off somebody else's shuffle as their own.
    let mut copied = h.shuffles[1].1.clone();
    copied.prev = Some(h.shuffles[1].0.clone());
    refused(t.cheat(2, "raw_shuffle", copied).await, "not a fair shuffle");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hand_cannot_be_rigged_while_it_is_played() {
    let t = Table::seated(CHEAT_DNA, 2, SLOW).await;
    t.drive_all(0).await;
    let h = t.held().await;
    let deck = h.shuffles[1].0.clone();
    let holes: Vec<_> = h.holes.iter().map(|x| x.0.clone()).collect();
    let by_first = h.holes[0].1.clone();
    // The other player's cards are at 2 and 3 for the first seat, 0 and 1 for the
    // second. Either way, these are not the shares that are owed.
    let wrong: Vec<holdem_core::deck::Share> = t.peek(0, "my_shares", (&deck, vec![0usize, 1])).await;
    refused(t.cheat(0, "raw_holes", HoleShares { shares: wrong.clone(), ..by_first.clone() }).await, "not your share");
    refused(t.cheat(0, "raw_holes", HoleShares { shares: vec![], ..by_first }).await, "not your share");

    // Heads up, the button acts first.
    let start = Point { deck: deck.clone(), after: None, shares: holes.clone() };
    let mv = |at: &Point, action| Move { round: 0, at: at.clone(), action, shares: vec![] };
    refused(t.cheat(1, "raw_move", mv(&start, Call)).await, "not waiting for that");
    refused(t.cheat(0, "raw_move", mv(&start, Check)).await, "illegal move");
    refused(t.cheat(0, "raw_move", mv(&start, RaiseTo(15))).await, "illegal move");
    refused(t.cheat(0, "raw_move", mv(&start, RaiseTo(1001))).await, "illegal move");
    refused(t.cheat(0, "raw_move", mv(&start, Fold)).await, "not your share");
    let early = Point { shares: holes[..1].to_vec(), ..start.clone() };
    refused(t.cheat(0, "raw_move", mv(&early, Call)).await, "not waiting for that");
    let twice = Point { shares: vec![holes[0].clone(), holes[0].clone()], ..start.clone() };
    refused(t.cheat(0, "raw_move", mv(&twice, Call)).await, "not waiting for that");
    let stray = Move { round: 1, ..mv(&start, Call) };
    refused(t.cheat(0, "raw_move", stray).await, "different hand");

    // No peeking at the board, and no showing before the end.
    let flop: Vec<holdem_core::deck::Share> = t.peek(0, "my_shares", (&deck, vec![4usize, 5, 6])).await;
    let board = |at: &Point, shares: &[_]| BoardShares { round: 0, at: at.clone(), shares: shares.to_vec() };
    refused(t.cheat(0, "raw_board", board(&start, &flop)).await, "not waiting for that");
    let show = |at: &Point, shares: &[_]| Show { round: 0, at: at.clone(), shares: shares.to_vec() };
    refused(t.cheat(0, "raw_show", show(&start, &wrong)).await, "not waiting for that");
    let end = |at: &Point, shows: &[ActionHash], stacks: [u32; 2]| HandEnd {
        round: 0,
        open: h.opens[0].0.clone(),
        reached: Reached::Dealt(at.clone(), shows.to_vec()),
        stacks: stacks.to_vec(),
    };
    refused(t.cheat(1, "raw_end", end(&start, &[], [980, 1020])).await, "still have time");

    // On to the flop, with the shares of it made by hand.
    for (i, action) in [(0, Call), (1, Check)] {
        let _: ActionHash = t.call(i, "act", ActInput { round: 0, action }).await.unwrap();
        t.sync().await;
    }
    let after = Some(t.held().await.moves[1].0.clone());
    let due = Point { deck: deck.clone(), after, shares: vec![] };
    refused(t.cheat(0, "raw_board", board(&due, &flop[..2])).await, "not your share");
    refused(t.cheat(1, "raw_board", board(&due, &flop)).await, "not your share");
    let mut swapped = flop.clone();
    swapped.swap(0, 1);
    refused(t.cheat(0, "raw_board", board(&due, &swapped)).await, "not your share");
    refused(t.cheat(0, "raw_move", mv(&due, Check)).await, "not waiting for that");
    let one = t.cheat(0, "raw_board", board(&due, &flop)).await.unwrap();
    t.sync().await;
    let copied = Point { shares: vec![one], ..due.clone() };
    refused(t.cheat(1, "raw_board", board(&copied, &flop)).await, "independently");

    // To the river and the showdown.
    t.drive_all(0).await;
    let v = t.play_along(0, Some(Street::River)).await;
    assert_eq!((v.board.len(), v.to_act), (5, Some(1)));
    for i in [1, 0] {
        let _: ActionHash = t.call(i, "act", ActInput { round: 0, action: Check }).await.unwrap();
        t.sync().await;
    }
    let now = t.held().await;
    let last = Point { after: Some(now.moves.last().unwrap().0.clone()), ..due };
    refused(t.cheat(1, "raw_show", show(&last, &wrong)).await, "not your share");
    refused(t.cheat(0, "raw_end", end(&last, &[], [1000, 1000])).await, "still have time");
    t.drive_all(0).await;
    let v = t.view(0, 0).await;
    let done = t.held().await;
    let shows: Vec<_> = done.shows.iter().map(|s| s.0.clone()).collect();
    let [a, b] = v.stacks()[..] else { panic!() };
    refused(t.cheat(0, "raw_end", end(&last, &shows, [a + 1, b - 1])).await, "do not add up");
    // With only the first player's cards on the table, they would win.
    refused(t.cheat(0, "raw_end", end(&last, &shows[..1], [1010, 990])).await, "still have time");
    let same = [shows[0].clone(), shows[0].clone()];
    refused(t.cheat(0, "raw_end", end(&last, &same, [a, b])).await, "shown twice");
    let real = done.ends[0].1.clone();
    assert_eq!(real.stacks, [a, b]);

    // The next hand cannot skip one, or keep the button where it was.
    let keys = vec![t.fresh_key(0, 1).await, t.fresh_key(1, 1).await];
    t.sync().await;
    let prev = Some(done.ends[0].0.clone());
    let next = HandOpen { round: 1, prev, button: 0, keys };
    refused(t.cheat(0, "raw_open", next.clone()).await, "button");
    refused(t.cheat(0, "raw_open", HandOpen { prev: None, button: 1, ..next }).await, "follows no other");

    // And nobody without a seat can say anything.
    for good in [&h.keys[0], &deck, &holes[0], &done.moves[0].0, &done.ends[0].0] {
        let verdict: ValidateCallbackResult = t.peek(0, "stranger_verdict", good).await;
        assert!(matches!(verdict, ValidateCallbackResult::Invalid(_)), "{verdict:?}");
    }
}
