//! Honest tables, from the lobby to a settled round.

use coup_core::{settle, Game, Side};
use coup_integrity::{Offer, TableProps};
use holochain::prelude::*;

mod common;
use common::*;

/// Everybody agrees on a finished round, and it is what the cards say.
async fn check_settled(t: &Table, game: Game, sides: &[Side]) {
    let house = t.view(DEALER).await;
    assert_eq!((house.phase.as_str(), house.game), ("settled", game));
    let coup = house.coup.as_ref().expect("the cards");
    let mut players_won = 0;
    for (i, side) in sides.iter().enumerate() {
        let seen = t.view(i + 1).await;
        assert_eq!((&seen.coup, &seen.seats), (&house.coup, &house.seats));
        let expect = settle(game, coup, *side, BET);
        let seat = &house.seats[i];
        assert_eq!(seat.side, Some(*side));
        assert_eq!((seat.outcome, seat.delta), (Some(expect.outcome), Some(expect.delta)));
        players_won += expect.delta;
        let h: History = t.call(i + 1, "get_history", ()).await.unwrap();
        assert_eq!(h.balance, 1000 + expect.delta);
    }
    let h: History = t.call(DEALER, "get_history", ()).await.unwrap();
    assert_eq!(h.balance, 1000 - players_won, "the house pays or collects the difference");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_players_meet_in_the_lobby_and_play_baccarat() {
    #[derive(serde::Deserialize, Debug, PartialEq, Clone)]
    struct TableSpec {
        network_seed: String,
        properties: TableProps,
    }
    #[derive(serde::Deserialize, Debug)]
    struct OfferView {
        hash: ActionHash,
        game: Game,
        waiting: u8,
    }

    let lobby = Table::lobby(HONEST_DNA, 3).await;
    let game = Game::Baccarat;
    let offer = Offer { game, max_players: 2, move_timeout_secs: 600 };
    let offer: ActionHash = lobby.call(DEALER, "post_offer", offer).await.unwrap();
    lobby.sync().await;
    for i in [1, 2] {
        let found: Vec<OfferView> = lobby.call(i, "open_offers", 300u32).await.unwrap();
        assert_eq!((found.len(), &found[0].hash, found[0].game), (1, &offer, game));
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
    assert_eq!(spec.properties.game, game);

    let t = lobby.sit(&spec.network_seed, &spec.properties).await;
    let sides = [Side::Player, Side::Banker];
    t.bets_in(&sides).await;
    t.open_seed(1).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    t.open_seed(2).await;
    t.drive_dealer().await;
    check_settled(&t, game, &sides).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_of_dragon_tiger() {
    let t = Table::seated(HONEST_DNA, Game::DragonTiger, 2, 600).await;
    let sides = [Side::Dragon, Side::Tie];
    t.drive_dealer().await;
    let wrong = PlaceBetInput { round: ROUND, amount: BET, side: Side::Banker };
    refused(t.call::<_, ActionHash>(1, "place_bet", wrong).await, "no such bet");
    t.bets_in(&sides).await;
    let late = PlaceBetInput { round: ROUND, amount: BET, side: Side::Tie };
    refused(t.call::<_, ActionHash>(1, "place_bet", late).await, "betting has closed");
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.drive_dealer().await;
    let coup = t.view(1).await.coup.unwrap();
    assert_eq!((coup.first.len(), coup.second.len()), (1, 1));
    check_settled(&t, Game::DragonTiger, &sides).await;
    assert_eq!(t.drive_dealer().await, DealerStep::Idle);
}
