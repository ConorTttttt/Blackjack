//! Modified clients against `validate`: each test plays through the `cheat`
//! zome, which publishes entries the honest coordinator would never build.

use blackjack_core::{canonical_deck, shoe_root};
use coup_core::{Game, Side, Stake, MAX_BET};
use coup_integrity::*;
use holochain::prelude::*;

mod common;
use common::*;

const SALT: [u8; 32] = [11; 32];

#[tokio::test(flavor = "multi_thread")]
async fn a_dealer_cannot_change_the_deck_or_the_draw() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 1, 3600).await;
    t.bets_in(&[Side::Player]).await;
    t.open_seed(1).await;
    let h = t.held().await;
    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let deal = |cards: &[blackjack_core::Card], reveals: &[ActionHash]| Deal {
        round: ROUND,
        open: h.opens[0].clone(),
        reveals: reveals.to_vec(),
        show: None,
        decisions: vec![],
        cards: cards.to_vec(),
        salt,
    };
    let mut swapped = cards.clone();
    swapped.swap(0, 1);
    let mut doubled = cards.clone();
    doubled[0] = doubled[1];
    let twice = [h.seeds[0].clone(), h.seeds[0].clone()];
    for (d, why) in [
        (deal(&swapped, &h.seeds), "not the deck sealed before the bets"),
        (deal(&doubled, &h.seeds), "not a legal 52-card deck"),
        (deal(&cards[..51], &h.seeds), "not a legal 52-card deck"),
        (deal(&cards, &[]), "still has time to reveal"),
        (deal(&cards, &twice), "seat order"),
        (deal(&cards, &h.bets), "not the expected entry type"),
        (Deal { round: 1, ..deal(&cards, &h.seeds) }, "different round"),
    ] {
        refused(t.cheat(DEALER, "raw_deal", d).await, why);
    }
    refused(t.cheat(1, "raw_deal", deal(&cards, &h.seeds)).await, "only the dealer deals");

    // An illegal deck, even one honestly committed to, can never be dealt.
    let mut stacked = canonical_deck();
    stacked[1] = stacked[0];
    let commit = ShoeCommit { round: 1, merkle_root: shoe_root(&stacked, &SALT), deck_count: 52 };
    let commit = t.cheat(DEALER, "raw_commit", commit).await.unwrap();
    t.sync().await;
    let bet = Bet { round: 1, stakes: vec![on(Side::Tie)], seed_hash: blackjack_core::seed_hash(&SALT), commit: commit.clone() };
    let bet = t.cheat(1, "raw_bet", bet).await.unwrap();
    t.sync().await;
    let open = RoundOpen { round: 1, commit, bets: vec![bet.clone()] };
    let open = t.cheat(DEALER, "raw_open", open).await.unwrap();
    t.sync().await;
    let seed = SeedReveal { round: 1, open: open.clone(), bet, seed: SALT };
    let seed = t.cheat(1, "raw_seed", seed).await.unwrap();
    t.sync().await;
    let dealt = Deal { round: 1, open, reveals: vec![seed], show: None, decisions: vec![], cards: stacked, salt: SALT };
    refused(t.cheat(DEALER, "raw_deal", dealt).await, "not a legal 52-card deck");

    // The honest deal still goes through after all that.
    t.drive_dealer().await;
    assert_eq!(t.view(1).await.phase, "settled");
}

#[tokio::test(flavor = "multi_thread")]
async fn seeds_and_bets_are_locked_in_before_anyone_can_choose() {
    let t = Table::seated(CHEAT_DNA, Game::DragonTiger, 2, 3600).await;
    t.drive_dealer().await;
    let commit = t.held().await.commits[0].clone();
    let stakes = |stakes| Bet { round: ROUND, stakes, seed_hash: SALT, commit: commit.clone() };
    let bet = |amount, on| stakes(vec![Stake { on, amount }]);
    refused(t.cheat(1, "raw_bet", stakes(vec![])).await, "at least one stake");
    refused(t.cheat(1, "raw_bet", stakes(vec![on(Side::Tie); 2])).await, "only once");
    refused(t.cheat(1, "raw_bet", bet(BET, Side::Player)).await, "no such bet");
    refused(t.cheat(1, "raw_bet", bet(0, Side::Tie)).await, "out of range");
    refused(t.cheat(1, "raw_bet", bet(MAX_BET + 1, Side::Tie)).await, "out of range");
    refused(t.cheat(DEALER, "raw_bet", bet(BET, Side::Tie)).await, "the dealer cannot bet");

    t.bets_in(&[Side::Dragon, Side::Tiger]).await;
    let h = t.held().await;
    let open = |bets: Vec<ActionHash>| RoundOpen { round: ROUND, commit: commit.clone(), bets };
    refused(t.cheat(DEALER, "raw_open", open(vec![])).await, "at least one bet");
    let twice = vec![h.bets[0].clone(), h.bets[0].clone()];
    refused(t.cheat(DEALER, "raw_open", open(twice)).await, "seat order");
    refused(t.cheat(1, "raw_open", open(h.bets.clone())).await, "only the dealer");

    // A player swaps in a different seed, or opens someone else's.
    for bet in &h.bets {
        let r = SeedReveal { round: ROUND, open: h.opens[0].clone(), bet: bet.clone(), seed: SALT };
        let err = t.cheat(1, "raw_seed", r).await.unwrap_err();
        assert!(
            err.contains("does not match the one locked in") || err.contains("only the bettor"),
            "{err}"
        );
    }

    // Changing sides, or dropping a bet, after the seeds are open: well-formed,
    // but the first on the author's chain stands.
    t.open_seed(1).await;
    t.open_seed(2).await;
    t.cheat(1, "raw_bet", bet(BET, Side::Tie)).await.unwrap();
    t.cheat(DEALER, "raw_open", open(vec![h.bets[0].clone()])).await.unwrap();
    t.sync().await;
    t.drive_dealer().await;
    let v = t.view(2).await;
    assert_eq!(v.phase, "settled");
    let sides: Vec<_> = v.seats.iter().map(|s| s.stakes.clone()).collect();
    assert_eq!(sides, [vec![on(Side::Dragon)], vec![on(Side::Tiger)]]);
    assert!(v.seats.iter().all(|s| s.delta.is_some()));
}

#[tokio::test(flavor = "multi_thread")]
async fn peers_refuse_forgeries_strangers_and_misplaced_links() {
    let t = Table::seated(CHEAT_DNA, Game::Baccarat, 1, 3600).await;
    t.drive_dealer().await;
    t.bet(1, Side::Banker).await;
    let h = t.held().await;
    let (commit, bet) = (h.commits[0].clone(), h.bets[0].clone());

    let verdicts: (bool, bool) = t.peek(DEALER, "forged_commit_verdicts", commit.clone()).await;
    assert_eq!(verdicts, (true, true), "(StoreEntry, StoreRecord) refused");
    let stranger: ValidateCallbackResult =
        t.peek(DEALER, "stranger_verdict", commit.clone()).await;
    assert!(format!("{stranger:?}").contains("seated at this table"), "{stranger:?}");

    refused(t.cheat(1, "raw_link", (ROUND, commit)).await, "only an entry's author");
    refused(t.cheat(1, "raw_link", (ROUND + 1, bet.clone())).await, "wrong place");
    let link = t.cheat(1, "raw_link", (ROUND, bet)).await.unwrap();
    refused(t.cheat(1, "raw_unlink", link).await, "append-only");
}
