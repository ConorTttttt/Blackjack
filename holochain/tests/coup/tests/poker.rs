//! Three Card Poker: the one game here with a choice in the middle of it.

use coup_core::{poker, Coup, Game, Outcome, Side, Stake};
use coup_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const LIMIT: u32 = 15;

fn ante() -> Vec<Stake> {
    vec![on(Side::Ante), Stake { on: Side::PairPlus, amount: 5 }]
}

/// Bets in, seeds open, cards shown.
async fn shown(dna: &str, players: usize, limit: u32) -> Table {
    let t = Table::seated(dna, Game::ThreeCardPoker, players, limit).await;
    t.drive_dealer().await;
    for i in 1..=players {
        t.stake(i, ante()).await;
    }
    t.drive_dealer().await;
    for i in 1..=players {
        t.open_seed(i).await;
    }
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    t
}

#[tokio::test(flavor = "multi_thread")]
async fn one_plays_and_one_folds() {
    let t = Table::seated(HONEST_DNA, Game::ThreeCardPoker, 2, 600).await;
    t.drive_dealer().await;
    let place = |stakes| t.call::<_, ActionHash>(1, "place_bet", PlaceBetInput { round: ROUND, stakes });
    refused(place(vec![on(Side::PairPlus)]).await, "needs an ante");
    // There has to be enough left to play the hand with.
    refused(place(vec![Stake { on: Side::Ante, amount: 501 }]).await, "exceeds your 1000 credits");
    t.stake(1, ante()).await;
    t.stake(2, ante()).await;
    t.drive_dealer().await;
    refused(t.decide(1, true).await, "no cards have been shown");
    t.open_seed(1).await;
    t.open_seed(2).await;
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);

    let v = t.view(1).await;
    assert_eq!((v.phase.as_str(), &v.coup), ("deciding", &None));
    let cards: Vec<_> = v.seats.iter().map(|s| s.cards.unwrap()).collect();
    assert!(v.seats.iter().all(|s| s.played.is_none() && s.hand.is_some()));
    t.decide(1, true).await.unwrap();
    refused(t.decide(1, false).await, "already decided");
    assert_eq!(t.drive_dealer().await, DealerStep::WaitingOnPlayers);
    t.decide(2, false).await.unwrap();
    t.drive_dealer().await;

    let v = t.view(DEALER).await;
    assert_eq!(v.phase, "settled");
    let Some(Coup::Showdown(dealer)) = &v.coup else {
        panic!("no showdown");
    };
    assert!(cards.iter().flatten().all(|c| !dealer.cards.contains(c)));
    let played = poker::showdown(&ante(), poker::value(&cards[0]), poker::value(&dealer.cards));
    let got: Vec<_> = v.seats.iter().map(|s| (s.cards, s.played, s.outcome, s.delta)).collect();
    assert_eq!(got, [
        (Some(cards[0]), Some(true), Some(played.outcome), Some(played.delta)),
        (Some(cards[1]), Some(false), Some(Outcome::Fold), Some(-30)),
    ]);
    for i in 1..=2 {
        assert_eq!(t.view(i).await.seats, v.seats);
        let h: History = t.call(i, "get_history", ()).await.unwrap();
        assert_eq!(h.balance, 1000 + v.seats[i - 1].delta.unwrap());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_plays_the_hand_by_the_book() {
    let t = shown(HONEST_DNA, 2, LIMIT).await;
    t.decide(1, false).await.unwrap();
    wait_secs(LIMIT + 6).await; // the limit, plus the dealer's grace period
    refused(t.decide(2, true).await, "run out");
    t.drive_dealer().await;
    let v = t.view(2).await;
    assert_eq!(v.phase, "settled");
    let silent = &v.seats[1];
    let book = poker::by_the_book(poker::value(&silent.cards.unwrap()));
    assert_eq!(silent.played, Some(book));
    assert_eq!(silent.outcome == Some(Outcome::Fold), !book);
    assert_eq!(v.seats[0].outcome, Some(Outcome::Fold));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_that_quits_after_showing_owes_the_most_each_hand_could_win() {
    let t = shown(HONEST_DNA, 2, LIMIT).await;
    t.decide(1, true).await.unwrap();
    t.decide(2, false).await.unwrap();
    refused(t.call::<_, ActionHash>(1, "claim_default", ROUND).await, "still has time");
    wait_secs(LIMIT).await;
    let _: ActionHash = t.call(2, "claim_default", ROUND).await.unwrap();
    t.sync().await;
    let v = t.view(DEALER).await;
    assert_eq!((v.phase.as_str(), &v.coup), ("settled", &None));
    let owed = poker::dealer_defaults(&ante(), v.seats[0].cards.map(|c| poker::value(&c)));
    assert_eq!((v.seats[0].outcome, v.seats[0].delta), (Some(owed.outcome), Some(owed.delta)));
    assert_eq!((v.seats[1].outcome, v.seats[1].delta), (Some(Outcome::Fold), Some(-30)));
}

#[tokio::test(flavor = "multi_thread")]
async fn hands_and_decisions_cannot_be_faked_or_left_out() {
    let t = Table::seated(CHEAT_DNA, Game::ThreeCardPoker, 2, LIMIT * 2).await;
    t.drive_dealer().await;
    t.stake(1, ante()).await;
    t.stake(2, ante()).await;
    t.drive_dealer().await;
    t.open_seed(1).await;
    let first = t.held().await;
    t.open_seed(2).await;

    // Skipping straight to the result is refused, and so is a show without a seed.
    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let open = first.opens[0].clone();
    let mut seeds: Vec<ActionHash> = t.peek(1, "my_seeds", ()).await;
    seeds.extend(t.peek::<_, Vec<ActionHash>>(2, "my_seeds", ()).await);
    let deal = |show: Option<&ActionHash>, decisions: &[ActionHash]| Deal {
        round: ROUND,
        open: open.clone(),
        reveals: seeds.clone(),
        show: show.cloned(),
        decisions: decisions.to_vec(),
        cards: cards.clone(),
        salt,
    };
    refused(t.cheat(DEALER, "raw_deal", deal(None, &[])).await, "hands come first");
    let hasty = Show { round: ROUND, open: open.clone(), reveals: first.seeds.clone(), hands: vec![] };
    refused(t.cheat(DEALER, "raw_show", hasty).await, "still has time to reveal");

    t.drive_dealer().await;
    let show = t.held().await.shows[0].clone();
    let honest: Show = t.peek(DEALER, "read_show", show.clone()).await;
    let mut swapped = honest.clone();
    swapped.hands.swap(0, 1);
    refused(t.cheat(DEALER, "raw_show", swapped).await, "not the cards this player was dealt");
    let mut short = honest.clone();
    short.hands[1].pop();
    refused(t.cheat(DEALER, "raw_show", short).await, "gets three cards");
    refused(t.cheat(1, "raw_show", honest).await, "only the dealer shows");

    let decision = |play| Decision { round: ROUND, show: show.clone(), play };
    refused(t.cheat(DEALER, "raw_decision", decision(true)).await, "no hand in this round");
    refused(t.cheat(DEALER, "raw_deal", deal(Some(&show), &[])).await, "still has time to decide");
    t.decide(1, true).await.unwrap();
    let one = t.held().await.decisions;
    t.decide(2, true).await.unwrap();
    // Thinking better of it: well-formed, but the first one stands.
    t.cheat(2, "raw_decision", decision(false)).await.unwrap();
    t.sync().await;
    let both_ways = [one[0].clone(), one[0].clone()];
    refused(t.cheat(DEALER, "raw_deal", deal(Some(&show), &both_ways)).await, "seat order");

    // A dealer that waits, then says player 2 never answered: only a dispute.
    wait_secs(LIMIT * 2).await;
    refused(t.cheat(1, "raw_decision", decision(true)).await, "run out");
    t.cheat(DEALER, "raw_deal", deal(Some(&show), &one)).await.unwrap();
    t.sync().await;
    let v = t.view(2).await;
    assert_eq!((v.phase.as_str(), v.seats[1].played), ("disputed", Some(true)));
    assert!(v.seats.iter().all(|s| s.delta.is_none()));
}
