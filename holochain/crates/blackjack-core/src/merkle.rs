//! The shoe commitment: a Merkle tree over the 52 cards of a shuffled deck.
//! A direct port of `src/deck-commit.ts` — the leaf/node byte layout and tags
//! match exactly, so a root built here equals one built by the TypeScript
//! dealer for the same shoe and salt.
//!
//! 64 leaves (52 cards + 12 fixed pad leaves), tree depth 6. Each real leaf is
//! `SHA-256(0x00 ‖ "blackjack:card:v1" ‖ u16(index) ‖ rank ‖ suit ‖ cardSalt)`,
//! with a 16-byte per-card salt derived from one 32-byte master salt.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::deck::{Card, DECK_SIZE};

const LEAF_COUNT: usize = 64;
pub const TREE_DEPTH: usize = 6;

const LEAF_PREFIX: u8 = 0x00;
const NODE_PREFIX: u8 = 0x01;
const LEAF_TAG: &[u8] = b"blackjack:card:v1";
const SALT_TAG: &[u8] = b"blackjack:cardsalt:v1";
const PAD_TAG: &[u8] = b"blackjack:pad:v1";

pub type Hash = [u8; 32];

/// The proof opening one card leaf against the shoe root.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct CardProof {
    /// The 16-byte per-card salt for this leaf.
    pub card_salt: [u8; 16],
    /// Sibling hashes from the leaf up to the root, leaf-first (length 6).
    pub path: Vec<Hash>,
}

fn sha256(parts: &[&[u8]]) -> Hash {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    let digest = h.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    out
}

fn u16be(n: u16) -> [u8; 2] {
    n.to_be_bytes()
}

fn pad_leaf() -> Hash {
    sha256(&[&[LEAF_PREFIX], PAD_TAG])
}

/// The 16-byte salt for one card position, derived from the master salt.
pub fn derive_card_salt(master_salt: &[u8; 32], index: u16) -> [u8; 16] {
    let full = sha256(&[SALT_TAG, master_salt, &u16be(index)]);
    let mut out = [0u8; 16];
    out.copy_from_slice(&full[..16]);
    out
}

fn leaf_hash(index: u16, card: &Card, card_salt: &[u8; 16]) -> Hash {
    sha256(&[
        &[LEAF_PREFIX],
        LEAF_TAG,
        &u16be(index),
        &[card.rank, card.suit],
        card_salt,
    ])
}

fn node_hash(left: &Hash, right: &Hash) -> Hash {
    sha256(&[&[NODE_PREFIX], left, right])
}

/// All tree layers: `layers[0]` are the 64 leaves; `layers[TREE_DEPTH]` is the
/// single root.
pub fn build_layers(cards: &[Card], salt: &[u8; 32]) -> Vec<Vec<Hash>> {
    let pad = pad_leaf();
    let mut leaves = Vec::with_capacity(LEAF_COUNT);
    for i in 0..LEAF_COUNT {
        if i < cards.len() {
            leaves.push(leaf_hash(i as u16, &cards[i], &derive_card_salt(salt, i as u16)));
        } else {
            leaves.push(pad);
        }
    }
    let mut layers = vec![leaves];
    while layers.last().map(|l| l.len()).unwrap_or(0) > 1 {
        let below = layers.last().unwrap();
        let mut up = Vec::with_capacity(below.len() / 2);
        let mut i = 0;
        while i < below.len() {
            up.push(node_hash(&below[i], &below[i + 1]));
            i += 2;
        }
        layers.push(up);
    }
    layers
}

/// The committed root for a shoe and salt.
pub fn shoe_root(cards: &[Card], salt: &[u8; 32]) -> Hash {
    build_layers(cards, salt)
        .last()
        .and_then(|top| top.first().copied())
        .unwrap_or([0u8; 32])
}

/// The proof opening the card at `index`.
pub fn card_proof(layers: &[Vec<Hash>], salt: &[u8; 32], index: u16) -> CardProof {
    let mut idx = index as usize;
    let mut path = Vec::with_capacity(TREE_DEPTH);
    for level in layers.iter().take(TREE_DEPTH) {
        path.push(level[idx ^ 1]);
        idx >>= 1;
    }
    CardProof {
        card_salt: derive_card_salt(salt, index),
        path,
    }
}

/// Recompute the root from `card` + its proof and check it against `root`.
pub fn verify_card_proof(root: &Hash, index: u16, card: &Card, proof: &CardProof) -> bool {
    if index as usize >= DECK_SIZE {
        return false;
    }
    if !card.is_valid() {
        return false;
    }
    if proof.path.len() != TREE_DEPTH {
        return false;
    }
    let mut idx = index as usize;
    let mut cursor = leaf_hash(index, card, &proof.card_salt);
    for sibling in &proof.path {
        cursor = if idx & 1 == 1 {
            node_hash(sibling, &cursor)
        } else {
            node_hash(&cursor, sibling)
        };
        idx >>= 1;
    }
    &cursor == root
}

/// Rebuild the root from a full reveal and confirm it.
pub fn reveal_matches_root(cards: &[Card], salt: &[u8; 32], root: &Hash) -> bool {
    cards.len() == DECK_SIZE && &shoe_root(cards, salt) == root
}
