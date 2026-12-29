/* Wire types mirroring the `table` coordinator zome. */

export type Card = { rank: number; suit: number };

export type Outcome =
  | "player_blackjack"
  | "player_win"
  | "dealer_bust"
  | "push"
  | "dealer_win"
  | "player_bust";

export type ActKind = "hit" | "stand" | "double";

export type HandResultView = {
  outcome: Outcome;
  delta: number;
  player_total: number;
  dealer_total: number;
};

export type RoundView = {
  commit_root: number[] | null;
  commit_hash: Uint8Array | null;
  bet_hash: Uint8Array | null;
  bet_amount: number | null;
  /** the player's 32-byte contribution to the shuffle */
  cut_seed: number[] | null;
  player_cards: Card[];
  dealer_up: Card | null;
  dealer_cards: Card[];
  hole_revealed: boolean;
  actions: ActKind[];
  settled: HandResultView | null;
  settle_claims: number;
  settle_dispute: boolean;
  shoe_revealed: boolean;
  commit_is_mine: boolean;
  bet_is_mine: boolean;
};

export type HandSummary = {
  round: number;
  seat: "player" | "dealer";
  bet: number | null;
  outcome: Outcome | null;
  delta: number | null;
  settled: boolean;
  disputed: boolean;
  at: number; // ms since epoch
};

export type History = {
  starting_chips: number;
  balance: number;
  hands: HandSummary[];
};

export type DealerStep =
  | { step: "committed" }
  | { step: "dealt"; seq: number }
  | { step: "claimed" }
  | { step: "revealed" }
  | { step: "waiting_on_player" }
  | { step: "idle" };

export const RANKS = ["A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K"];
export const SUITS = ["♣", "♦", "♥", "♠"]; // C D H S
export const RED_SUITS = new Set([1, 2]);

export function cardLabel(c: Card): string {
  return `${RANKS[c.rank] ?? "?"}${SUITS[c.suit] ?? "?"}`;
}

export function handTotal(cards: Card[]): { total: number; soft: boolean; bust: boolean } {
  let total = 0;
  let aces = 0;
  for (const c of cards) {
    if (c.rank === 0) {
      aces++;
      total += 11;
    } else if (c.rank >= 9) {
      total += 10;
    } else {
      total += c.rank + 1;
    }
  }
  while (total > 21 && aces > 0) {
    total -= 10;
    aces--;
  }
  return { total, soft: aces > 0, bust: total > 21 };
}

export const OUTCOME_TEXT: Record<Outcome, string> = {
  player_blackjack: "Blackjack",
  player_win: "You win",
  dealer_bust: "Dealer busts — you win",
  push: "Push",
  dealer_win: "Dealer wins",
  player_bust: "Bust",
};

export type TablePhase =
  | "waiting_for_shoe"
  | "betting"
  | "dealing"
  | "player_turn"
  | "awaiting_card"
  | "dealer_turn"
  | "settling"
  | "dispute"
  | "settled";

/** Project a `RoundView` snapshot onto a coarse phase for the UI. */
export function derivePhase(v: RoundView | null): TablePhase {
  if (!v) return "waiting_for_shoe";
  if (v.settled) return "settled";
  if (v.settle_dispute) return "dispute";
  if (v.settle_claims >= 1) return "settling";
  if (v.commit_root == null) return "waiting_for_shoe";
  if (v.bet_amount == null) return "betting";
  if (v.player_cards.length < 2) return "dealing";

  const pv = handTotal(v.player_cards);
  const hits = v.actions.filter((a) => a === "hit" || a === "double").length;
  const draws = v.player_cards.length - 2;
  const lastStand = v.actions[v.actions.length - 1] === "stand";
  const doubled = v.actions.includes("double");
  // Only a two-card 21 ends the turn by itself; after a hit to 21 the player
  // still has to stand, and the dealer waits for it.
  const natural = v.player_cards.length === 2 && pv.total === 21;
  const playerDone = lastStand || doubled || pv.bust || natural;

  if (!playerDone && hits > draws) return "awaiting_card";
  if (!playerDone && !v.hole_revealed) return "player_turn";
  return "dealer_turn";
}

export const PHASE_HINT: Record<TablePhase, string> = {
  waiting_for_shoe: "Waiting for the house to seal a shoe",
  betting: "Place your bet",
  dealing: "Dealing",
  player_turn: "Your move",
  awaiting_card: "Dealing your card",
  dealer_turn: "Dealer plays",
  settling: "Confirm the result to settle",
  dispute: "The two results disagree",
  settled: "Hand settled",
};
