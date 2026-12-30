/**
 * Wire types for every blob the game publishes.
 *
 * Peerkit blobs are opaque bytes, so each of these is serialized as canonical
 * JSON (see `crypto.ts`). Because the blob store replicates everything to
 * everyone, blobs arriving from the network are untrusted input: the `is*`
 * guards below check structure, and `game-state.ts` checks signatures and the
 * shoe proofs.
 *
 * The table has two asymmetric roles. The dealer authors `game_open`,
 * `shoe_commit`, `deal`, `round_result` and `shoe_reveal`; the player authors
 * `bet` and `player_action`; either may author `leave`.
 */

import type { Card } from "./deck.js";
import { isCard } from "./deck.js";
import type { CardProof } from "./deck-commit.js";
import { isCardProof } from "./deck-commit.js";

export type PlayerActionKind = "hit" | "stand" | "double";

export const OUTCOMES = [
  "player_blackjack",
  "player_win",
  "dealer_bust",
  "push",
  "dealer_win",
  "player_bust",
] as const;
export type Outcome = (typeof OUTCOMES)[number];

type Common = {
  gameId: string;
  agentId: string;
  timestamp: number;
  signature: string;
};

/** The dealer opens the table and names both seats. `agentId === dealerId`. */
export type GameOpen = Common & {
  type: "game_open";
  dealerId: string;
  playerId: string;
  startingChips: number;
  minBet: number;
  maxBet: number;
};

/** The dealer seals a shoe for one round. Must precede that round's `bet`. */
export type ShoeCommit = Common & {
  type: "shoe_commit";
  round: number;
  /** hex Merkle root over the 52 cards (see `deck-commit.ts`). */
  merkleRoot: string;
  deckCount: number;
};

/** The player's wager for a round, with the cut applied to the deal order. */
export type Bet = Common & {
  type: "bet";
  round: number;
  amount: number;
  /** 0..deckCount-1: the k-th card dealt is sealed index `(k + cutOffset) % deckCount`. */
  cutOffset: number;
};

/**
 * The dealer places one card. Face-up cards carry `card` + `proof`; the hole
 * card is published face-down first (`card`/`proof` absent) and then again,
 * face-up, at showdown.
 */
export type Deal = Common & {
  type: "deal";
  round: number;
  /** 0-based position in this round's deal sequence. */
  seq: number;
  /** The sealed leaf index this card came from: `(seq + cutOffset) % deckCount`. */
  dealIndex: number;
  card?: Card;
  proof?: CardProof;
};

/** One player decision. `step` orders them into a gap-free prefix. */
export type PlayerAction = Common & {
  type: "player_action";
  round: number;
  step: number;
  action: PlayerActionKind;
};

/** The dealer's settlement of a finished round. Recomputed and checked. */
export type RoundResult = Common & {
  type: "round_result";
  round: number;
  outcome: Outcome;
  playerTotal: number;
  dealerTotal: number;
  /** The player's chip change: positive is a player win. */
  delta: number;
};

/** The dealer opens the round's shoe for audit. */
export type ShoeReveal = Common & {
  type: "shoe_reveal";
  round: number;
  cards: Card[];
  salt: string;
};

/** Either player ends the table after the named round. */
export type Leave = Common & {
  type: "leave";
  afterRound: number;
};

export type GameBlob =
  | GameOpen
  | ShoeCommit
  | Bet
  | Deal
  | PlayerAction
  | RoundResult
  | ShoeReveal
  | Leave;

export type Unsigned<T extends GameBlob> = Omit<T, "signature">;

function isRecord(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function hasCommon(v: Record<string, unknown>): boolean {
  return (
    typeof v.gameId === "string" &&
    typeof v.agentId === "string" &&
    typeof v.timestamp === "number" &&
    typeof v.signature === "string"
  );
}

/** A Merkle root exactly as `shoeRoot` writes it. */
const isRoot = (v: unknown): boolean => typeof v === "string" && /^[0-9a-f]{64}$/.test(v);

const isRound = (v: unknown): boolean => Number.isInteger(v) && (v as number) >= 0;

export function isGameOpen(v: unknown): v is GameOpen {
  return (
    isRecord(v) &&
    v.type === "game_open" &&
    hasCommon(v) &&
    typeof v.dealerId === "string" &&
    typeof v.playerId === "string" &&
    Number.isFinite(v.startingChips) &&
    Number.isFinite(v.minBet) &&
    Number.isFinite(v.maxBet)
  );
}

export function isShoeCommit(v: unknown): v is ShoeCommit {
  return (
    isRecord(v) &&
    v.type === "shoe_commit" &&
    hasCommon(v) &&
    isRound(v.round) &&
    isRoot(v.merkleRoot) &&
    Number.isInteger(v.deckCount)
  );
}

export function isBet(v: unknown): v is Bet {
  return (
    isRecord(v) &&
    v.type === "bet" &&
    hasCommon(v) &&
    isRound(v.round) &&
    Number.isInteger(v.amount) &&
    (v.amount as number) > 0 &&
    Number.isInteger(v.cutOffset) &&
    (v.cutOffset as number) >= 0
  );
}

export function isDeal(v: unknown): v is Deal {
  return (
    isRecord(v) &&
    v.type === "deal" &&
    hasCommon(v) &&
    isRound(v.round) &&
    Number.isInteger(v.seq) &&
    (v.seq as number) >= 0 &&
    Number.isInteger(v.dealIndex) &&
    (v.dealIndex as number) >= 0 &&
    (v.card === undefined || isCard(v.card)) &&
    (v.proof === undefined || isCardProof(v.proof))
  );
}

export function isPlayerAction(v: unknown): v is PlayerAction {
  return (
    isRecord(v) &&
    v.type === "player_action" &&
    hasCommon(v) &&
    isRound(v.round) &&
    Number.isInteger(v.step) &&
    (v.step as number) >= 0 &&
    (v.action === "hit" || v.action === "stand" || v.action === "double")
  );
}

export function isRoundResult(v: unknown): v is RoundResult {
  return (
    isRecord(v) &&
    v.type === "round_result" &&
    hasCommon(v) &&
    isRound(v.round) &&
    (OUTCOMES as readonly string[]).includes(v.outcome as string) &&
    Number.isInteger(v.playerTotal) &&
    Number.isInteger(v.dealerTotal) &&
    Number.isInteger(v.delta)
  );
}

export function isShoeReveal(v: unknown): v is ShoeReveal {
  return (
    isRecord(v) &&
    v.type === "shoe_reveal" &&
    hasCommon(v) &&
    isRound(v.round) &&
    typeof v.salt === "string" &&
    Array.isArray(v.cards) &&
    v.cards.every(isCard)
  );
}

export function isLeave(v: unknown): v is Leave {
  return (
    isRecord(v) &&
    v.type === "leave" &&
    hasCommon(v) &&
    Number.isInteger(v.afterRound) &&
    (v.afterRound as number) >= 0
  );
}

export function isGameBlob(v: unknown): v is GameBlob {
  return (
    isGameOpen(v) ||
    isShoeCommit(v) ||
    isBet(v) ||
    isDeal(v) ||
    isPlayerAction(v) ||
    isRoundResult(v) ||
    isShoeReveal(v) ||
    isLeave(v)
  );
}
