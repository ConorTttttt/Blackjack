//! Modified clients against `validate`: each test plays through the `cheat`
//! zome, which publishes entries the honest coordinator would never build.

use holochain::prelude::*;

mod common;
use common::*;

use blackjack_core::deck::{canonical_deck, deal_order, shuffle_with_seed, Card, Outcome};
use blackjack_core::merkle::{build_layers, card_proof, shoe_root};
use blackjack_core::rules::PlayerAction;
use table_integrity::{Bet, Deal, PlayerMove, SettleClaim, ShoeCommit, ShoeReveal};

const SEED: [u8; 32] = [11; 32];

/// Pick a player seed for which the hand opens with no natural and a player
/// total low enough to hit safely, so every scenario has a real decision.
fn quiet_cut() -> [u8; 32] {
    use blackjack_core::deck::hand_value;
    let sealed = shuffle_with_seed(&SEED);
    let root = shoe_root(&sealed, &SEED);
    (0..=255u8)
        .map(|b| [b; 32])
        .find(|cut| {
            let o = deal_order(&root, cut);
            let c = |k: usize| sealed[o[k] as usize];
            hand_value(&[c(0), c(2)]).total <= 9 && hand_value(&[c(1), c(3)]).total != 21
        })
        .unwrap()
}

impl Table {
    async fn cheat_dealer<I: serde::Serialize + std::fmt::Debug>(
        &self,
        f: &str,
        i: I,
    ) -> Result<ActionHash, String> {
        let z = self.dealer_cell.zome("cheat");
        let r: Result<ActionHash, _> = self.dealer().call_fallible(&z, f, i).await;
        r.map_err(|e| format!("{e:?}"))
    }
    async fn cheat_player<I: serde::Serialize + std::fmt::Debug>(
        &self,
        f: &str,
        i: I,
    ) -> Result<ActionHash, String> {
        let z = self.player_cell.zome("cheat");
        let r: Result<ActionHash, _> = self.player().call_fallible(&z, f, i).await;
        r.map_err(|e| format!("{e:?}"))
    }
    async fn view(&self) -> RoundView {
        let z = self.player_cell.zome("table");
        self.player().call(&z, "get_round", ROUND).await
    }
    /// Honest opening: sealed shoe and a bet. Returns (commit, bet).
    async fn open(&self) -> (ActionHash, ActionHash) {
        let commit: ActionHash = self
            .dealer()
            .call(
                &self.dealer_cell.zome("table"),
                "commit_shoe",
                CommitShoeInput { round: ROUND, seed: SEED },
            )
            .await;
        self.sync().await;
        let bet: ActionHash = self
            .player()
            .call(
                &self.player_cell.zome("table"),
                "place_bet",
                PlaceBetInput {
                    round: ROUND,
                    amount: 20,
                    commit: commit.clone(),
                    cut_seed: Some(quiet_cut()),
                },
            )
            .await;
        self.sync().await;
        (commit, bet)
    }
}

fn refused(result: Result<ActionHash, String>, why: &str) {
    let err = result.expect_err(&format!("should be refused: {why}"));
    assert!(err.contains(why), "expected {why:?}, got {err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn dealer_cannot_forge_cards_or_shoes() {
    let t = Table::setup(CHEAT_DNA).await;
    let (commit, bet) = t.open().await;

    let sealed = shuffle_with_seed(&SEED);
    let layers = build_layers(&sealed, &SEED);
    let order = deal_order(&shoe_root(&sealed, &SEED), &quiet_cut());
    let deal = |seq: u16, index: u16, card: Card| Deal {
        round: ROUND,
        seq,
        deal_index: index,
        bet: bet.clone(),
        card: Some(card),
        proof: Some(card_proof(&layers, &SEED, index)),
    };

    // A different card in the right place.
    let real = sealed[order[0] as usize];
    let fake = Card { rank: (real.rank + 1) % 13, suit: real.suit };
    refused(
        t.cheat_dealer("raw_deal", deal(0, order[0], fake)).await,
        "not backed by the shoe commitment",
    );
    // A genuine, provable card taken from the wrong place.
    refused(
        t.cheat_dealer("raw_deal", deal(0, order[1], sealed[order[1] as usize])).await,
        "wrong sealed index",
    );
    // Past the end of the deck.
    refused(
        t.cheat_dealer("raw_deal", deal(60, order[0], real)).await,
        "out of range",
    );
    // An illegal deck at the audit, even one honestly committed to.
    let mut stacked = canonical_deck();
    stacked[1] = stacked[0];
    let bad_commit = t
        .cheat_dealer(
            "raw_commit",
            ShoeCommit { round: ROUND, merkle_root: shoe_root(&stacked, &SEED), deck_count: 52 },
        )
        .await
        .unwrap();
    refused(
        t.cheat_dealer(
            "raw_reveal",
            ShoeReveal { round: ROUND, commit: bad_commit, cards: stacked, salt: SEED },
        )
        .await,
        "not a legal 52-card deck",
    );
    // A legal deck that is not the one committed to.
    refused(
        t.cheat_dealer(
            "raw_reveal",
            ShoeReveal { round: ROUND, commit, cards: canonical_deck(), salt: SEED },
        )
        .await,
        "does not rebuild the committed root",
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn both_dht_authorities_refuse_a_forged_entry() {
    let t = Table::setup(CHEAT_DNA).await;
    let (commit, _) = t.open().await;
    let verdicts: (bool, bool) = t
        .dealer()
        .call(&t.dealer_cell.zome("cheat"), "forged_commit_verdicts", commit)
        .await;
    assert_eq!(verdicts, (true, true), "(StoreEntry, StoreRecord) refused");
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicates_do_not_rewrite_the_hand() {
    let t = Table::setup(CHEAT_DNA).await;
    let (commit, bet) = t.open().await;
    let first_cut = t.view().await.cut_seed;

    // The honest coordinator will not place a second bet...
    let again: Result<ActionHash, _> = t
        .player()
        .call_fallible(
            &t.player_cell.zome("table"),
            "place_bet",
            PlaceBetInput { round: ROUND, amount: 1, commit: commit.clone(), cut_seed: None },
        )
        .await;
    assert!(format!("{again:?}").contains("already bet"), "{again:?}");

    // ...and once the dealer has dealt, a forced one changes nothing.
    t.drive_dealer().await;
    let second_bet = Bet { round: ROUND, amount: 1, cut_seed: [1; 32], commit };
    t.cheat_player("raw_bet", second_bet).await.unwrap();

    // Hit, see the card, then try to take it back.
    let mv = |action| PlayerMove { round: ROUND, step: 0, action, bet: bet.clone() };
    t.cheat_player("raw_move", mv(PlayerAction::Hit)).await.unwrap();
    t.sync().await;
    t.drive_dealer().await;
    let hit = t.view().await;
    assert_eq!(hit.player_cards.len(), 3);
    t.cheat_player("raw_move", mv(PlayerAction::Stand)).await.unwrap();
    t.sync().await;

    let v = t.view().await;
    assert_eq!(v.bet_hash, Some(bet));
    assert_eq!((v.bet_amount, v.cut_seed), (Some(20), first_cut));
    assert_eq!(v.actions, ["hit"]);
    assert_eq!(v.player_cards, hit.player_cards);
}

#[tokio::test(flavor = "multi_thread")]
async fn links_only_index_the_authors_own_entry() {
    let t = Table::setup(CHEAT_DNA).await;
    let (commit, bet) = t.open().await;
    refused(
        t.cheat_player("raw_link", (ROUND, commit)).await,
        "only an entry's author",
    );
    refused(
        t.cheat_player("raw_link", (ROUND + 1, bet.clone())).await,
        "wrong round",
    );
    let link = t.cheat_player("raw_link", (ROUND, bet)).await.unwrap();
    refused(t.cheat_player("raw_unlink", link).await, "append-only");
}

#[tokio::test(flavor = "multi_thread")]
async fn settlement_cannot_be_faked() {
    let t = Table::setup(CHEAT_DNA).await;
    let (commit, bet) = t.open().await;
    t.drive_dealer().await;

    // No settling before the shoe is opened for audit.
    let input = SettleClaimInput { round: ROUND, commit: commit.clone(), bet: bet.clone() };
    let early: Result<ActionHash, _> = t
        .player()
        .call_fallible(&t.player_cell.zome("table"), "settle_claim", input)
        .await;
    assert!(format!("{early:?}").contains("not revealed"), "{early:?}");

    let stand = PlayerMove {
        round: ROUND,
        step: 0,
        action: PlayerAction::Stand,
        bet: bet.clone(),
    };
    let stand = t.cheat_player("raw_move", stand).await.unwrap();
    t.sync().await;
    assert_eq!(t.drive_dealer().await, DealerStep::Idle);

    // An audit forged by padding a `ShoeCommit` with a reveal's fields.
    let mut cards = canonical_deck();
    cards[1] = cards[0];
    let disguised = ShoeReveal { round: ROUND, commit: commit.clone(), cards, salt: SEED };
    let disguised = t
        .cheat_dealer("raw_reveal_disguised_as_commit", disguised)
        .await
        .unwrap();
    t.sync().await;

    let claim = |reveal: ActionHash, commit: ActionHash| SettleClaim {
        round: ROUND,
        commit,
        bet: bet.clone(),
        reveal,
        deals: vec![],
        actions: vec![stand.clone()],
        outcome: Outcome::PlayerWin,
        player_total: 21,
        dealer_total: 17,
        delta: 20,
    };
    refused(
        t.cheat_player("raw_claim", claim(disguised, commit.clone())).await,
        "not the expected entry type",
    );

    // The dealer swaps in a second shoe it has also revealed.
    let deck = canonical_deck();
    let other = ShoeCommit { round: ROUND, merkle_root: shoe_root(&deck, &SEED), deck_count: 52 };
    let other = t.cheat_dealer("raw_commit", other).await.unwrap();
    let reveal = ShoeReveal { round: ROUND, commit: other.clone(), cards: deck, salt: SEED };
    let reveal = t.cheat_dealer("raw_reveal", reveal).await.unwrap();
    t.sync().await;
    refused(
        t.cheat_dealer("raw_claim", claim(reveal.clone(), other)).await,
        "not placed against",
    );
    refused(
        t.cheat_dealer("raw_claim", claim(reveal, commit.clone())).await,
        "reveal of a different shoe",
    );

    // After all that, the honest hand still settles.
    let input = SettleClaimInput { round: ROUND, commit, bet };
    let _: ActionHash = t
        .player()
        .call(&t.player_cell.zome("table"), "settle_claim", input)
        .await;
    t.sync().await;
    let v = t.view().await;
    assert!(v.settled.is_some() && !v.settle_dispute && v.shoe_revealed);
}
