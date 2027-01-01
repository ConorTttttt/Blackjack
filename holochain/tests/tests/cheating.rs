//! Modified clients against `validate`: each test plays through the `cheat`
//! zome, which publishes entries the honest coordinator would never build.

use blackjack_core::deck::{canonical_deck, deal_order, joint_seed, seed_hash, Card};
use blackjack_core::merkle::{build_layers, card_proof, shoe_root};
use blackjack_core::PlayerAction::{Hit, Stand};
use holochain::prelude::*;
use table_integrity::*;

mod common;
use common::*;

const SEED: [u8; 32] = [11; 32];

#[tokio::test(flavor = "multi_thread")]
async fn dealer_cannot_forge_cards_or_shoes() {
    let t = Table::seated(CHEAT_DNA, 1, 3600).await;
    t.drive_dealer().await;
    let h = t.held().await;
    // The test supplies the player's seed, so it can predict the deal order.
    let bet = Bet {
        round: ROUND,
        amount: BET,
        seed_hash: seed_hash(&SEED),
        commit: h.commits[0].clone(),
    };
    let bet = t.cheat(1, "raw_bet", bet).await.unwrap();
    t.sync().await;
    t.drive_dealer().await;
    let open = t.held().await.opens[0].clone();
    let seed = SeedReveal { round: ROUND, open: open.clone(), bet, seed: SEED };
    let seed = t.cheat(1, "raw_seed", seed).await.unwrap();
    t.sync().await;
    let start = RoundStart { round: ROUND, open, reveals: vec![seed] };
    let start = t.cheat(DEALER, "raw_start", start).await.unwrap();

    let shoe: Vec<SealedShoe> = t.peek(DEALER, "my_shoes", ()).await;
    let SealedShoe { cards, salt, .. } = shoe[0].clone();
    let layers = build_layers(&cards, &salt);
    let order = deal_order(&shoe_root(&cards, &salt), &joint_seed(&[SEED]));
    let deal = |seq: u16, index: u16, card: Card| Deal {
        round: ROUND,
        start: start.clone(),
        seq,
        deal_index: index,
        card: Some(card),
        proof: Some(card_proof(&layers, &salt, index)),
    };
    let real = cards[order[0] as usize];
    let fake = Card { rank: (real.rank + 1) % 13, suit: real.suit };
    let next = cards[order[1] as usize];
    let hidden = Deal { card: None, proof: None, ..deal(0, order[0], real) };
    for (d, why) in [
        (deal(0, order[0], fake), "not backed by the shoe commitment"),
        // A genuine, provable card taken from the wrong place.
        (deal(0, order[1], next), "wrong sealed index"),
        (deal(60, order[0], real), "out of range"),
        (hidden, "only the hole card"),
    ] {
        refused(t.cheat(DEALER, "raw_deal", d).await, why);
    }
    t.cheat(DEALER, "raw_deal", deal(0, order[0], real)).await.unwrap();

    // An illegal deck at the audit, even one honestly committed to.
    let mut stacked = canonical_deck();
    stacked[1] = stacked[0];
    let commit = ShoeCommit {
        round: ROUND,
        merkle_root: shoe_root(&stacked, &SEED),
        deck_count: 52,
    };
    let commit = t.cheat(DEALER, "raw_commit", commit).await.unwrap();
    let reveal = |commit: &ActionHash, cards| ShoeReveal {
        round: ROUND,
        commit: commit.clone(),
        cards,
        salt: SEED,
    };
    refused(
        t.cheat(DEALER, "raw_reveal", reveal(&commit, stacked)).await,
        "not a legal 52-card deck",
    );
    refused(
        t.cheat(DEALER, "raw_reveal", reveal(&h.commits[0], canonical_deck())).await,
        "does not rebuild the committed root",
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn seeds_and_bets_are_locked_in_before_anyone_can_choose() {
    let t = Table::seated(CHEAT_DNA, 2, 3600).await;
    t.bets_in().await;
    let h = t.held().await;
    let open = |bets: Vec<ActionHash>| RoundOpen {
        round: ROUND,
        commit: h.commits[0].clone(),
        bets,
    };
    refused(t.cheat(DEALER, "raw_open", open(vec![])).await, "at least one bet");
    let twice = vec![h.bets[0].clone(), h.bets[0].clone()];
    refused(t.cheat(DEALER, "raw_open", open(twice)).await, "seat order");
    refused(t.cheat(1, "raw_open", open(h.bets.clone())).await, "only the dealer");

    // A player swaps in a different seed, or opens someone else's.
    for bet in &h.bets {
        let r = SeedReveal { round: ROUND, open: h.opens[0].clone(), bet: bet.clone(), seed: SEED };
        let err = t.cheat(1, "raw_seed", r).await.unwrap_err();
        assert!(
            err.contains("does not match the one locked in") || err.contains("only the bettor"),
            "{err}"
        );
    }

    // Having seen the seeds, the dealer tries to reopen with fewer bets. The
    // entry is well-formed, but the first one on the dealer's chain stands.
    t.open_seed(1).await;
    t.open_seed(2).await;
    let one = open(vec![h.bets[0].clone()]);
    t.cheat(DEALER, "raw_open", one).await.unwrap();
    t.sync().await;
    let v = t.view(2).await;
    assert!(v.seats.iter().all(|s| s.bet == Some(BET)), "{v:?}");
    t.drive_dealer().await;
    assert!(t.view(2).await.seats.iter().all(|s| s.cards.len() >= 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_player_cannot_take_back_a_move() {
    let t = table_with_decisions(CHEAT_DNA, 1, 3600).await;
    let start = t.held().await.starts[0].clone();
    t.act(1, Hit).await;
    t.drive_dealer().await;
    let hit = t.view(1).await.seats.remove(0);
    assert!(hit.cards.len() >= 3);
    let undo = PlayerMove { round: ROUND, start: start.clone(), step: 0, action: Stand };
    t.cheat(1, "raw_move", undo).await.unwrap();
    t.sync().await;
    assert_eq!(t.view(1).await.seats[0].cards, hit.cards);

    let not_mine = PlayerMove { round: ROUND, start, step: 0, action: Hit };
    refused(t.cheat(DEALER, "raw_move", not_mine).await, "no live hand");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_cannot_be_settled_early_or_unaudited() {
    let t = table_with_decisions(CHEAT_DNA, 1, 3600).await;
    let h = t.held().await;
    let settlement = |deals: &[ActionHash], moves: &[ActionHash], audit: &[ActionHash]| Settlement {
        round: ROUND,
        open: h.opens[0].clone(),
        reveals: vec![],
        evidence: Some(Evidence {
            start: h.starts[0].clone(),
            deals: deals.to_vec(),
            moves: moves.to_vec(),
            timeouts: vec![],
        }),
        shoe_reveal: audit.first().cloned(),
    };
    refused(
        t.cheat(DEALER, "raw_settlement", settlement(&h.deals, &[], &[])).await,
        "waiting on a player",
    );
    t.act(1, Stand).await;
    t.drive_dealer().await;
    let done = t.held().await;
    refused(
        t.cheat(DEALER, "raw_settlement", settlement(&done.deals, &done.moves, &[])).await,
        "waiting on the dealer",
    );

    // An audit forged by padding a `ShoeCommit` with a reveal's fields.
    let mut cards = canonical_deck();
    cards[1] = cards[0];
    let fake = ShoeReveal { round: ROUND, commit: h.commits[0].clone(), cards, salt: SEED };
    let fake = t.cheat(DEALER, "raw_reveal_disguised_as_commit", fake).await.unwrap();
    refused(
        t.cheat(DEALER, "raw_settlement", settlement(&done.deals, &done.moves, &[fake])).await,
        "not the expected entry type",
    );
    // A real audit, of some other shoe.
    let deck = canonical_deck();
    let other = ShoeCommit { round: ROUND, merkle_root: shoe_root(&deck, &SEED), deck_count: 52 };
    let other = t.cheat(DEALER, "raw_commit", other).await.unwrap();
    let audit = ShoeReveal { round: ROUND, commit: other, cards: deck, salt: SEED };
    let audit = t.cheat(DEALER, "raw_reveal", audit).await.unwrap();
    refused(
        t.cheat(DEALER, "raw_settlement", settlement(&done.deals, &done.moves, &[audit])).await,
        "different shoe",
    );
    t.sync().await;
    assert_eq!(t.view(1).await.phase, "settled", "the honest result stands throughout");
}

#[tokio::test(flavor = "multi_thread")]
async fn peers_refuse_forgeries_strangers_and_misplaced_links() {
    let t = Table::seated(CHEAT_DNA, 1, 3600).await;
    t.drive_dealer().await;
    t.bet(1).await;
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

#[tokio::test(flavor = "multi_thread")]
async fn only_its_author_takes_an_offer_off_the_list() {
    let lobby = Table::lobby(CHEAT_DNA, 2).await;
    let listed = |i| lobby.call::<_, Vec<serde::de::IgnoredAny>>(i, "open_offers", 300u32);
    let offer = Offer { max_players: 1, move_timeout_secs: 600 };
    let offer: ActionHash = lobby.call(DEALER, "post_offer", offer).await.unwrap();
    lobby.sync().await;

    let _: () = lobby.call(1, "withdraw_offer", &offer).await.unwrap();
    let links: Vec<ActionHash> = lobby.peek(1, "offer_links", ()).await;
    refused(lobby.cheat(1, "raw_unlink", links[0].clone()).await, "append-only");
    assert_eq!(listed(1).await.unwrap().len(), 1, "still on offer");

    for _ in 0..2 {
        let _: () = lobby.call(DEALER, "withdraw_offer", &offer).await.unwrap();
    }
    lobby.sync().await;
    assert_eq!(listed(1).await.unwrap().len(), 0);
}
