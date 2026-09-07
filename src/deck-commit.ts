/**
 * The shoe commitment: a Merkle tree over the 52 cards of a shuffled deck.
 *
 * Before a bet is placed the dealer publishes only the root. Each card is then
 * dealt with a proof that opens its one leaf, so the player can check on the
 * spot that the card matches what was sealed and that the dealer is drawing
 * positions in order. The full shoe plus master salt is revealed at the end of
 * the round, which is when an out-of-order deal or an illegal 52-card deck is
 * caught.
 *
 * What a per-card proof does NOT establish: that the dealer shuffled fairly.
 * The dealer chose the order; a proof only binds them to it. The player's
 * `cutOffset` rotates the deal sequence, the way cutting a physical deck does,
 * which de-correlates the order from the positions cards actually land in.
 *
 * Adapted from the Battleship-on-Peerkit `merkle.ts` (100-square board -> 52-
 * card deck; occupancy bit -> card).
 */

import type { Card } from "./deck.js";
import { DECK_SIZE, cardAt, isCard, rankByte, suitByte } from "./deck.js";
import { sha256Bytes } from "./crypto.js";

/** Leaves padded to the next power of two so proofs are a fixed length. */
export const LEAF_COUNT = 1 << Math.ceil(Math.log2(DECK_SIZE)); // 64
export const TREE_DEPTH = Math.log2(LEAF_COUNT); // 6

const enc = new TextEncoder();

const LEAF_PREFIX = 0x00;
const NODE_PREFIX = 0x01;

const LEAF_TAG = enc.encode("blackjack:card:v1");
const SALT_TAG = enc.encode("blackjack:cardsalt:v1");
const PAD_LEAF = sha256Bytes(
  concat(Uint8Array.of(LEAF_PREFIX), enc.encode("blackjack:pad:v1")),
);

function concat(...parts: Uint8Array[]): Uint8Array {
  const total = parts.reduce((n, p) => n + p.length, 0);
  const out = new Uint8Array(total);
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

function u16(n: number): Uint8Array {
  return Uint8Array.of((n >> 8) & 0xff, n & 0xff);
}
function toHex(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("hex");
}
function fromHex(hex: string): Uint8Array {
  return new Uint8Array(Buffer.from(hex, "hex"));
}

/**
 * The 16-byte salt for one card position, derived from the master salt so the
 * dealer keeps only that one value. Without it, two identical ranks would hash
 * to the same leaf and the player could confirm guesses about undealt cards.
 */
export function deriveCardSalt(masterSaltHex: string, index: number): Uint8Array {
  return sha256Bytes(
    concat(SALT_TAG, fromHex(masterSaltHex), u16(index)),
  ).slice(0, 16);
}

/** SHA-256(0x00 ‖ tag ‖ index ‖ rank ‖ suit ‖ cardSalt). */
function leafHash(index: number, card: Card, cardSalt: Uint8Array): Uint8Array {
  return sha256Bytes(
    concat(
      Uint8Array.of(LEAF_PREFIX),
      LEAF_TAG,
      u16(index),
      Uint8Array.of(rankByte(card.rank), suitByte(card.suit)),
      cardSalt,
    ),
  );
}

function nodeHash(left: Uint8Array, right: Uint8Array): Uint8Array {
  return sha256Bytes(concat(Uint8Array.of(NODE_PREFIX), left, right));
}

export type ShoeTree = {
  /** hex(root), the value published in `shoe_commit`. */
  root: string;
  /** The master salt this tree was built from. */
  salt: string;
  /** The 52 cards, in shoe order. */
  cards: Card[];
  /** layers[0] are the 64 leaves; layers[TREE_DEPTH] is the single root. */
  layers: Uint8Array[][];
};

export function buildShoeTree(cards: Card[], salt: string): ShoeTree {
  const leaves: Uint8Array[] = [];
  for (let i = 0; i < LEAF_COUNT; i++) {
    leaves.push(i < cards.length ? leafHash(i, cards[i]!, deriveCardSalt(salt, i)) : PAD_LEAF);
  }
  const layers: Uint8Array[][] = [leaves];
  while (layers[layers.length - 1]!.length > 1) {
    const below = layers[layers.length - 1]!;
    const up: Uint8Array[] = [];
    for (let i = 0; i < below.length; i += 2) {
      up.push(nodeHash(below[i]!, below[i + 1]!));
    }
    layers.push(up);
  }
  return { root: toHex(layers[layers.length - 1]![0]!), salt, cards, layers };
}

/** hex(root) for a shoe and salt, without keeping the tree around. */
export function shoeRoot(cards: Card[], salt: string): string {
  return buildShoeTree(cards, salt).root;
}

export type CardProof = {
  /** hex(16-byte per-card salt). */
  cardSalt: string;
  /** Sibling hashes from the leaf up to the root, leaf-first. */
  path: string[];
};

export function isCardProof(v: unknown): v is CardProof {
  return (
    typeof v === "object" &&
    v !== null &&
    typeof (v as CardProof).cardSalt === "string" &&
    Array.isArray((v as CardProof).path) &&
    (v as CardProof).path.every((h) => typeof h === "string")
  );
}

/** The proof opening the card at `index` against the shoe root. */
export function cardProof(tree: ShoeTree, index: number): CardProof {
  let idx = index;
  const path: string[] = [];
  for (let level = 0; level < TREE_DEPTH; level++) {
    path.push(toHex(tree.layers[level]![idx ^ 1]!));
    idx >>= 1;
  }
  return { cardSalt: toHex(deriveCardSalt(tree.salt, index)), path };
}

/**
 * Recompute the root from `card` + its proof and check it against `root`.
 *
 * The card is passed in (it is the one the dealer put on the wire); this only
 * confirms that exact card was the one sealed at `index`.
 */
export function verifyCardProof(
  root: string,
  index: number,
  card: Card,
  proof: CardProof,
): boolean {
  if (!Number.isInteger(index) || index < 0 || index >= DECK_SIZE) return false;
  if (!isCard(card)) return false;
  if (!Array.isArray(proof.path) || proof.path.length !== TREE_DEPTH) return false;
  if (!/^[0-9a-f]{32}$/i.test(proof.cardSalt)) return false;
  if (!proof.path.every((h) => /^[0-9a-f]{64}$/i.test(h))) return false;

  let idx = index;
  let cursor: Uint8Array;
  try {
    cursor = leafHash(index, card, fromHex(proof.cardSalt));
  } catch {
    return false;
  }
  for (const siblingHex of proof.path) {
    const sibling = fromHex(siblingHex);
    cursor = idx & 1 ? nodeHash(sibling, cursor) : nodeHash(cursor, sibling);
    idx >>= 1;
  }
  return toHex(cursor) === root.toLowerCase();
}

/** Rebuild the shoe root from a full reveal and confirm it, cheaply. */
export function revealMatchesRoot(cards: Card[], salt: string, root: string): boolean {
  return cards.length === DECK_SIZE && shoeRoot(cards, salt) === root.toLowerCase();
}

/** Exported for tests: the canonical index a card sits at in an unshuffled deck. */
export function canonicalIndexOf(card: Card): number {
  for (let i = 0; i < DECK_SIZE; i++) {
    const c = cardAt(i);
    if (c.rank === card.rank && c.suit === card.suit) return i;
  }
  return -1;
}
