//! Honest tables, from the lobby to a settled round.

use blackjack_core::deck::{hand_value, settle_round};
use blackjack_core::PlayerAction::{Hit, Stand};
use std::time::Duration;

use holochain::prelude::*;
use table_integrity::{Offer, TableProps};

mod common;
use common::*;

/// Everyone plays "hit below 17" at once until the round is over.
async fn play_out(t: &Table) {
    for _ in 0..12 {
        let v = t.view(1).await;
        if v.phase == "settled" {
            return;
        }
        for (i, seat) in v.seats.iter().enumerate() {
            if seat.status == "deciding" {
                let act = if hand_value(&seat.cards).total < 17 { Hit } else { Stand };
                t.act(i + 1, act).await;
            }
        }
        t.drive_dealer().await;
    }
    panic!("round never settled: {:?}", t.view(1).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn two_players_meet_in_the_lobby_and_beat_or_lose_to_one_dealer() {
    #[derive(serde::Deserialize, Debug, PartialEq, Clone)]
    struct TableSpec {
        network_seed: String,
        properties: TableProps,
    }
    #[derive(serde::Deserialize, Debug)]
    struct OfferView {
        hash: ActionHash,
        waiting: u8,
    }

    let lobby = Table::lobby(HONEST_DNA, 3).await;
    let offer = Offer { max_players: 2, move_timeout_secs: 600 };
    let offer: ActionHash = lobby.call(DEALER, "post_offer", offer).await.unwrap();
    lobby.sync().await;
    let early: Option<TableSpec> = lobby.call(DEALER, "open_table", &offer).await.unwrap();
    assert_eq!(early, None, "no table without players");
    for i in [1, 2] {
        let found: Vec<OfferView> = lobby.call(i, "open_offers", 300u32).await.unwrap();
        assert_eq!((found.len(), &found[0].hash), (1, &offer));
        assert_eq!(found[0].waiting as usize, i - 1);
        let _: ActionHash = lobby.call(i, "accept_offer", &offer).await.unwrap();
        lobby.sync().await;
    }
    let spec: Option<TableSpec> = lobby.call(DEALER, "open_table", &offer).await.unwrap();
    let spec = spec.unwrap();
    lobby.sync().await;
    for i in [1, 2] {
        let seen: Option<TableSpec> = lobby.call(i, "table_for_offer", &offer).await.unwrap();
        assert_eq!(seen.as_ref(), Some(&spec), "everyone derives the same table");
    }
    assert_eq!(spec.properties.players, [lobby.key(1), lobby.key(2)]);

    let t = lobby.sit(&spec.network_seed, &spec.properties).await;
    t.opened().await;
    play_out(&t).await;

    // All three read the same result, and it is what the cards say.
    let views = [t.view(0).await, t.view(1).await, t.view(2).await];
    assert!(views[0].i_am_dealer && views[1].my_seat == Some(0) && views[2].my_seat == Some(1));
    assert!(views.iter().all(|v| v.shoe_revealed));
    assert_eq!(views[0].seats, views[1].seats);
    assert_eq!(views[1].seats, views[2].seats);
    let mut players_won = 0;
    for (i, seat) in views[0].seats.iter().enumerate() {
        let expect = settle_round(&seat.cards, &views[0].dealer_cards, BET);
        assert_eq!((seat.outcome, seat.delta), (Some(expect.outcome), Some(expect.delta)));
        players_won += expect.delta;
        let h: History = t.call(i + 1, "get_history", ()).await.unwrap();
        assert_eq!(h.balance, 1000 + expect.delta);
    }
    let house: History = t.call(DEALER, "get_history", ()).await.unwrap();
    assert_eq!(house.balance, 1000 - players_won, "the house pays or collects the difference");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_table_plays_on_without_someone_who_sits_out() {
    let t = Table::seated(HONEST_DNA, 2, 600).await;
    t.drive_dealer().await;
    t.bet(1).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers, "gives player 2 a chance");
    wait_secs(20).await;
    t.drive_dealer().await;
    let late = PlaceBetInput { round: ROUND, amount: BET };
    refused(t.call::<_, ActionHash>(2, "place_bet", late).await, "betting has closed");
    t.open_seed(1).await;
    t.drive_dealer().await;
    play_out(&t).await;
    let v = t.view(2).await;
    assert!(v.seats[0].delta.is_some());
    assert_eq!((v.seats[1].bet, v.seats[1].delta), (None, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_table_is_nudged_and_notices_when_the_dealer_goes() {
    let t = Table::seated(HONEST_DNA, 1, 600).await;
    // A cell can only be reached once it has been used, as it is by polling.
    t.view(1).await;
    assert!(t.call::<_, bool>(1, "dealer_online", ()).await.unwrap());
    assert!(t.call::<_, bool>(DEALER, "dealer_online", ()).await.unwrap());

    let mut signals = t.conductors[1].subscribe_to_app_signals("blackjack".into());
    t.drive_dealer().await;
    let heard = tokio::time::timeout(Duration::from_secs(20), signals.recv()).await;
    let Signal::App { cell_id, signal, .. } = heard.expect("no nudge").unwrap() else {
        panic!("not an app signal");
    };
    assert_eq!(cell_id, *t.cells[1].cell_id());
    #[derive(serde::Deserialize, Debug)]
    struct Nudge {
        r#type: String,
    }
    assert_eq!(signal.into_inner().decode::<Nudge>().unwrap().r#type, "changed");

    // Not `shutdown`: within one process, a stopped conductor goes on answering.
    let gone = t.conductors[DEALER].disable_app("blackjack".into(), DisabledAppReason::User);
    gone.await.unwrap();
    assert!(!t.call::<_, bool>(1, "dealer_online", ()).await.unwrap());
}
