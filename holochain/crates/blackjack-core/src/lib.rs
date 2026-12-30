//! Pure Blackjack rules and the shoe Merkle commitment.
//!
//! Ported from the TypeScript `src/deck.ts`, `src/deck-commit.ts` and the
//! game-logic core of `src/game-state.ts`. No Holochain, no I/O, no
//! randomness beyond an explicit seed — everything here is a deterministic
//! function so it can run unchanged inside the `table` integrity zome's
//! `validate` callback and in ordinary `cargo test`.

pub mod deck;
pub mod merkle;
pub mod round;

pub use deck::{
    blackjack_payout, canonical_deck, deal_order, joint_seed, seed_hash, dealer_must_hit, hand_value, is_blackjack, is_legal_deck,
    settle_round, shuffle_with_seed, Card, HandValue, Outcome, Settlement, DEALER_STANDS_AT,
    DECK_SIZE,
};
pub use merkle::{
    build_layers, card_proof, derive_card_salt, reveal_matches_root, shoe_root, verify_card_proof,
    CardProof, Hash, TREE_DEPTH,
};
pub use round::{
    dealer_defaults, hole_seq, play, seed_withheld, seq_of, settle_hand, Hand, HandResult, Next,
    Owed, PlayerAction, Round, LANE, MAX_PLAYERS,
};
