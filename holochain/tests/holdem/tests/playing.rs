use holdem_core::hand::{Action::*, Street};
use holdem_core::value::value;
use holdem_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const SLOW: u32 = 3600;

#[tokio::test(flavor = "multi_thread")]
async fn three_players_meet_and_play_two_hands() {
    #[derive(serde::Deserialize, Debug, PartialEq, Clone)]
    struct TableSpec {
        network_seed: String,
        properties: TableProps,
    }
    let lobby = Table::lobby(HONEST_DNA, 3).await;
    let offer = Offer { max_players: 5, move_timeout_secs: SLOW };
    let offer: ActionHash = lobby.call(0, "post_offer", offer).await.unwrap();
    lobby.sync().await;
    for i in [1, 2] {
        let _: ActionHash = lobby.call(i, "accept_offer", &offer).await.unwrap();
        lobby.sync().await;
    }
    let spec: Option<TableSpec> = lobby.call(0, "open_table", &offer).await.unwrap();
    let spec = spec.unwrap();
    lobby.sync().await;
    let seen: Option<TableSpec> = lobby.call(2, "table_for_offer", &offer).await.unwrap();
    assert_eq!(seen.as_ref(), Some(&spec));
    let t = lobby.sit(&spec.network_seed, &spec.properties).await;

    t.drive_all(0).await;
    let views = [t.view(0, 0).await, t.view(1, 0).await, t.view(2, 0).await];
    let mut dealt = Vec::new();
    for (i, v) in views.iter().enumerate() {
        assert_eq!((v.phase.as_str(), v.button, v.to_act, v.pot), ("betting", Some(0), Some(0), 15));
        for (j, s) in v.seats.iter().enumerate() {
            assert_eq!(s.cards.is_some(), i == j, "you see your own cards and nobody else's");
        }
        dealt.extend(v.seats[i].cards.unwrap());
        assert_eq!(v.options.is_some(), i == 0);
    }
    refused(t.call::<_, ActionHash>(1, "act", ActInput { round: 0, action: Fold }).await, "not your turn");

    let flop = t.play_along(0, Some(Street::Flop)).await;
    assert_eq!((flop.board.len(), flop.pot, flop.to_act), (3, 30, Some(1)));
    t.act(1, 0, RaiseTo(40)).await;
    let v = t.play_along(0, None).await;
    assert_eq!((v.phase.as_str(), v.board.len(), v.pot), ("settled", 5, 150));
    dealt.extend(&v.board);
    dealt.sort();
    dealt.dedup();
    assert_eq!(dealt.len(), 11, "no card twice");
    assert_eq!(v.board[..3], flop.board[..]);

    // Whoever had the best hand won, going by what each saw of their own.
    let score = |i: usize| {
        let cards: Vec<_> = v.board.iter().copied().chain(views[i].seats[i].cards.unwrap()).collect();
        value(&cards)
    };
    let best = (0..3).map(score).max().unwrap();
    for i in 0..3 {
        assert_eq!(v.seats[i].delta.unwrap() > 0, score(i) == best, "{v:?}");
        assert_eq!(v.seats[i].stack as i64, 1000 + v.seats[i].delta.unwrap());
    }
    for i in 1..3 {
        let other = t.view(i, 0).await;
        assert_eq!((other.deltas(), other.stacks()), (v.deltas(), v.stacks()));
    }

    // The next hand starts from there, with the button one to the left.
    t.drive_all(1).await;
    let next = t.view(1, 1).await;
    assert_eq!((next.button, next.to_act), (Some(1), Some(1)));
    assert_eq!(next.stacks().iter().sum::<u32>() + next.pot, 3000);
    assert_ne!(next.seats[1].cards, views[1].seats[1].cards);
    t.act(1, 1, Fold).await;
    t.act(2, 1, Fold).await;
    let end = t.view(2, 1).await;
    assert_eq!((end.phase.as_str(), end.deltas()), ("settled", vec![5, 0, -5]));
    for i in 0..3 {
        let h: History = t.call(i, "get_history", ()).await.unwrap();
        assert_eq!(h.rounds.len(), 2);
        assert_eq!(h.balance, i64::from(end.seats[i].stack));
        assert_eq!(h.rounds[1].delta, Some(end.deltas()[i]));
        assert_eq!(t.call::<_, u32>(i, "current_round", ()).await.unwrap(), 2);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fold_leaves_the_rest_able_to_play_on() {
    let t = Table::seated(HONEST_DNA, 3, SLOW).await;
    t.drive_all(0).await;
    t.act(0, 0, Fold).await;
    // The folded player's app is gone now, and nobody needs it.
    for (i, action) in [(1, RaiseTo(1000)), (2, Call)] {
        let _: ActionHash = t.call(i, "act", ActInput { round: 0, action }).await.unwrap();
        t.sync().await;
        t.drive(&[1, 2], 0).await;
    }
    // Not even to write the result down.
    wait_secs(6).await;
    t.drive(&[1, 2], 0).await;
    let v = t.view(0, 0).await;
    assert_eq!((v.phase.as_str(), v.board.len(), v.pot), ("settled", 5, 2000));
    assert_eq!(v.seats[0].delta, Some(0));
    assert_eq!(v.deltas()[1..].iter().sum::<i64>(), 0);
    // Only the hand that lost the pot could have stayed hidden.
    assert!(v.seats[1..].iter().any(|s| s.cards.is_some()));
    assert_eq!(t.view(1, 0).await.seats[0].cards, None, "a folded hand stays secret");
    assert_eq!(t.call::<_, u32>(1, "current_round", ()).await.unwrap(), 1);
}
