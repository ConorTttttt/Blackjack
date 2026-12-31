//! Honest tables, from the lobby to a settled round.

use coup_core::{settle, total, Coup, Game, Side, Stake};
use coup_integrity::{Offer, TableProps};
use std::time::Duration;

use holochain::prelude::*;

mod common;
use common::*;

/// Everybody agrees on a finished round, and it is what the cards say.
async fn check_settled(t: &Table, game: Game, bets: &[Vec<Stake>]) {
    let house = t.view(DEALER).await;
    assert_eq!((house.phase.as_str(), house.game), ("settled", game));
    let coup = house.coup.as_ref().expect("the cards");
    let mut players_won = 0;
    for (i, stakes) in bets.iter().enumerate() {
        let seen = t.view(i + 1).await;
        assert_eq!((&seen.coup, &seen.seats), (&house.coup, &house.seats));
        let expect = settle(game, coup.winner().unwrap(), stakes);
        let seat = &house.seats[i];
        assert_eq!((seat.bet, &seat.stakes), (Some(total(stakes)), stakes));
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
    check_settled(&t, game, &sides.map(|s| vec![on(s)])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_of_dragon_tiger() {
    let t = Table::seated(HONEST_DNA, Game::DragonTiger, 2, 600).await;
    let sides = [Side::Dragon, Side::Tie];
    t.drive_dealer().await;
    let wrong = PlaceBetInput { round: ROUND, stakes: vec![on(Side::Banker)] };
    refused(t.call::<_, ActionHash>(1, "place_bet", wrong).await, "no such bet");
    t.bets_in(&sides).await;
    let late = PlaceBetInput { round: ROUND, stakes: vec![on(Side::Tie)] };
    refused(t.call::<_, ActionHash>(1, "place_bet", late).await, "betting has closed");
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.drive_dealer().await;
    let Some(Coup::Hands(hands)) = t.view(1).await.coup else {
        panic!("no cards");
    };
    assert_eq!((hands.first.len(), hands.second.len()), (1, 1));
    check_settled(&t, Game::DragonTiger, &sides.map(|s| vec![on(s)])).await;
    assert_eq!(t.drive_dealer().await, DealerStep::Idle);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_of_andar_bahar() {
    let t = Table::seated(HONEST_DNA, Game::AndarBahar, 2, 600).await;
    let sides = [Side::Andar, Side::Bahar];
    t.bets_in(&sides).await;
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.drive_dealer().await;
    let Some(Coup::Hands(hands)) = t.view(1).await.coup else {
        panic!("no cards");
    };
    let last = if hands.winner == Side::Andar { hands.first.last() } else { hands.second.last() };
    assert_eq!(last.unwrap().rank, hands.joker.unwrap().rank);
    check_settled(&t, Game::AndarBahar, &sides.map(|s| vec![on(s)])).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spin_of_roulette_with_chips_all_over_the_table() {
    let t = Table::seated(HONEST_DNA, Game::Roulette, 2, 600).await;
    let bets = [
        vec![on(Side::Red), on(Side::Dozen(2)), Stake { on: Side::Straight(17), amount: 5 }],
        vec![on(Side::Black), on(Side::Column(3)), Stake { on: Side::Straight(0), amount: 5 }],
    ];
    t.drive_dealer().await;
    let place = |stakes| t.call::<_, ActionHash>(1, "place_bet", PlaceBetInput { round: ROUND, stakes });
    refused(place(vec![on(Side::Straight(37))]).await, "no such bet");
    // The balance has to cover everything on the table together.
    let too_much = [Side::Red, Side::Odd].map(|on| Stake { on, amount: 600 });
    refused(place(too_much.to_vec()).await, "exceeds your 1000 credits");
    for (i, stakes) in bets.iter().enumerate() {
        t.stake(i + 1, stakes.clone()).await;
    }
    t.drive_dealer().await;
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.drive_dealer().await;
    assert!(matches!(t.view(1).await.coup, Some(Coup::Pocket(0..=36))));
    check_settled(&t, Game::Roulette, &bets).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_throw_of_sic_bo() {
    let t = Table::seated(HONEST_DNA, Game::SicBo, 2, 600).await;
    let bets = [
        vec![on(Side::Small), on(Side::Single(4)), on(Side::Combo(2, 5))],
        vec![on(Side::Big), on(Side::Total(10)), on(Side::AnyTriple)],
    ];
    t.drive_dealer().await;
    for (i, stakes) in bets.iter().enumerate() {
        t.stake(i + 1, stakes.clone()).await;
    }
    t.drive_dealer().await;
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.drive_dealer().await;
    let Some(Coup::Dice(dice)) = t.view(1).await.coup else {
        panic!("no dice");
    };
    assert!(dice.iter().all(|d| (1..=6).contains(d)));
    check_settled(&t, Game::SicBo, &bets).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_table_is_nudged_and_notices_when_the_dealer_goes() {
    let t = Table::seated(HONEST_DNA, Game::DragonTiger, 1, 600).await;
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
