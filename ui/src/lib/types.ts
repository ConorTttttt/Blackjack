/* Wire types mirroring the `table` (Blackjack) and `coup` coordinator zomes. */

export type GameId = "blackjack" | "dragon_tiger" | "baccarat";

export type Card = { rank: number; suit: number };

export type Outcome =
  | "player_blackjack"
  | "player_win"
  | "dealer_bust"
  | "push"
  | "dealer_win"
  | "player_bust"
  | "dealer_forfeit"
  | "player_forfeit";

/** A game to deal: private with a `code`, else to the public lobby. */
export type HouseGame = { game: GameId; code?: string; size?: number };

/** What everybody clones to sit at the same table. */
export type TableSpec = {
  network_seed: string;
  /** `game` is absent for Blackjack, whose DNA deals nothing else */
  properties: { game?: GameId; dealer: string; players: string[]; move_timeout_secs: number };
};

export type ActKind = "hit" | "stand" | "double";

export type Phase = "waiting" | "betting" | "shuffling" | "playing" | "settled" | "disputed";

export type SeatView = {
  player: Uint8Array;
  bet: number | null;
  cards: Card[];
  doubled: boolean;
  status: "out" | "card" | "deciding" | "done";
  /** the step number this player's next decision takes */
  step: number;
  timed_out: boolean;
  /** when a deciding player will be stood, ms since epoch */
  deadline: number | null;
  outcome: Outcome | null;
  delta: number | null;
};

export type RoundView = {
  phase: Phase;
  i_am_dealer: boolean;
  /** index into `seats` */
  my_seat: number | null;
  seats: SeatView[];
  dealer_cards: Card[];
  hole_down: boolean;
  dealer_total: number;
  shoe_revealed: boolean;
  betting_closes: number | null;
  /** when the dealer defaults, if the round is waiting on it */
  dealer_deadline: number | null;
  can_claim: boolean;
};

// ---- Dragon Tiger and Baccarat

export type Side = "dragon" | "tiger" | "player" | "banker" | "tie";

export type CoupOutcome =
  | "win"
  | "lose"
  | "push"
  | "half_lost"
  | "dealer_forfeit"
  | "player_forfeit";

export type CoupSeatView = {
  player: Uint8Array;
  bet: number | null;
  side: Side | null;
  outcome: CoupOutcome | null;
  delta: number | null;
};

export type CoupView = {
  game: "dragon_tiger" | "baccarat";
  phase: Exclude<Phase, "playing">;
  i_am_dealer: boolean;
  my_seat: number | null;
  seats: CoupSeatView[];
  /** absent until settled, and if the dealer defaulted */
  coup: {
    first: Card[];
    second: Card[];
    first_total: number;
    second_total: number;
    winner: Side;
  } | null;
  betting_closes: number | null;
  dealer_deadline: number | null;
  can_claim: boolean;
};

export type RoundSummary = {
  round: number;
  bet: number | null;
  outcome: Outcome | CoupOutcome | null;
  /** Dragon Tiger and Baccarat only */
  side?: Side | null;
  winner?: Side | null;
  delta: number | null;
  settled: boolean;
  disputed: boolean;
  at: number; // ms since epoch
};

export type History = {
  starting_chips: number;
  balance: number;
  rounds: RoundSummary[];
};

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
  player_win: "Win",
  dealer_bust: "Dealer busts",
  push: "Push",
  dealer_win: "Dealer wins",
  player_bust: "Bust",
  dealer_forfeit: "Dealer quit: paid",
  player_forfeit: "Went quiet: lost",
};

export const COUP_OUTCOME_TEXT: Record<CoupOutcome, string> = {
  win: "Win",
  lose: "Lose",
  push: "Push",
  half_lost: "Tie: half back",
  dealer_forfeit: "Dealer quit: paid",
  player_forfeit: "Went quiet: lost",
};

export const SIDE_TEXT: Record<Side, string> = {
  dragon: "Dragon",
  tiger: "Tiger",
  player: "Player",
  banker: "Banker",
  tie: "Tie",
};

/** What a win pays on top of the stake; mirrors `winnings` in `coup-core`. */
export function winnings(side: Side, bet: number): number {
  if (side === "tie") return bet * 8;
  return side === "banker" ? Math.floor((bet * 95) / 100) : bet;
}
