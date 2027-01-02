/* Wire types mirroring the `table` (Blackjack), `coup` and `holdem` coordinator zomes. */

/** The games that share the `coup` DNA. */
export type CoupGameId =
  | "dragon_tiger"
  | "baccarat"
  | "andar_bahar"
  | "roulette"
  | "sic_bo"
  | "three_card_poker";
export type GameId = "blackjack" | CoupGameId | "holdem";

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

// ---- the `coup` games

export type NamedSide =
  | "dragon"
  | "tiger"
  | "player"
  | "banker"
  | "tie"
  | "andar"
  | "bahar"
  | "red"
  | "black"
  | "even"
  | "odd"
  | "low"
  | "high"
  | "small"
  | "big"
  | "any_triple"
  | "ante"
  | "pair_plus";
/** What a stake is on: a named spot, or a numbered one. */
export type Side =
  | NamedSide
  | { straight: number }
  | { dozen: number }
  | { column: number }
  | { total: number }
  | { single: number }
  | { double: number }
  | { triple: number }
  | { combo: [number, number] }
  /** not a spot, but what the dice came to */
  | { roll: Dice };
export type Dice = [number, number, number];
export type Stake = { on: Side; amount: number };

export type CoupOutcome =
  | "win"
  | "lose"
  | "push"
  | "half_lost"
  | "fold"
  | "dealer_forfeit"
  | "player_forfeit";

/** What three cards make, weakest first. */
export type PokerHand = "high_card" | "pair" | "flush" | "straight" | "trips" | "straight_flush";

/** Two hands dealt against each other. */
export type Hands = {
  /** Andar Bahar: the card both piles are trying to match */
  joker: Card | null;
  first: Card[];
  second: Card[];
  /** in Andar Bahar, how many cards each took */
  first_total: number;
  second_total: number;
  winner: Side;
};

export type CoupSeatView = {
  player: Uint8Array;
  /** everything staked, and on what */
  bet: number | null;
  stakes: Stake[];
  /** poker: this player's cards; `played` is null while they are deciding */
  cards: Card[] | null;
  hand: PokerHand | null;
  played: boolean | null;
  outcome: CoupOutcome | null;
  delta: number | null;
};

export type CoupView = {
  game: CoupGameId;
  phase: Exclude<Phase, "playing"> | "deciding";
  i_am_dealer: boolean;
  my_seat: number | null;
  seats: CoupSeatView[];
  /** absent until settled, and if the dealer defaulted */
  coup: {
    /** just the one that belongs to the game */
    hands?: Hands;
    pocket?: number;
    dice?: Dice;
    showdown?: { cards: Card[]; hand: PokerHand; qualifies: boolean };
  } | null;
  betting_closes: number | null;
  /** poker: when an undecided hand is played by the book */
  decide_by: number | null;
  dealer_deadline: number | null;
  can_claim: boolean;
};

// ---- Hold'em

export type HoldemAction = "fold" | "check" | "call" | { raise_to: number };
export type HoldemHand =
  | "high_card"
  | "pair"
  | "two_pair"
  | "trips"
  | "straight"
  | "flush"
  | "full_house"
  | "quads"
  | "straight_flush";

export type HoldemSeatView = {
  player: Uint8Array;
  /** only for a computer player, at a practice table */
  name?: string | null;
  /** chips not in the pot */
  stack: number;
  /** put in on this street, and over the whole hand */
  bet: number;
  paid: number;
  /** dealt in, or asking to be */
  in_hand: boolean;
  folded: boolean;
  cards: [Card, Card] | null;
  hand: HoldemHand | null;
  /** the hand is waiting for them */
  owing: boolean;
  quit: boolean;
  delta: number | null;
};

export type HoldemView = {
  game: "holdem";
  phase: "waiting" | "shuffling" | "betting" | "dealing" | "showdown" | "settled";
  /** opened the table, and starts each hand */
  i_am_dealer: boolean;
  my_seat: number | null;
  seats: HoldemSeatView[];
  button: number | null;
  street: "preflop" | "flop" | "turn" | "river" | null;
  board: Card[];
  pot: number;
  to_act: number | null;
  /** what we may do, on our turn; `raise_to` is the least and the most */
  options: { call: number; raise_to: [number, number] | null } | null;
  /** when time runs out for whoever the hand waits for */
  deadline: number | null;
};

export const HOLDEM_HAND_TEXT: Record<HoldemHand, string> = {
  high_card: "High card",
  pair: "Pair",
  two_pair: "Two pair",
  trips: "Three of a kind",
  straight: "Straight",
  flush: "Flush",
  full_house: "Full house",
  quads: "Four of a kind",
  straight_flush: "Straight flush",
};

export type RoundSummary = {
  round: number;
  /** what was staked, and how that came out; not for Hold'em, which has only `delta` */
  bet?: number | null;
  outcome?: Outcome | CoupOutcome | null;
  /** not for Blackjack */
  stakes?: Stake[];
  winner?: Side | null;
  delta: number | null;
  settled: boolean;
  disputed?: boolean;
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
  push: "Even",
  half_lost: "Tie: half back",
  fold: "Folded",
  dealer_forfeit: "Dealer quit: paid",
  player_forfeit: "Went quiet: lost",
};

const SIDE_TEXT: Record<NamedSide, string> = {
  dragon: "Dragon",
  tiger: "Tiger",
  player: "Player",
  banker: "Banker",
  tie: "Tie",
  andar: "Andar",
  bahar: "Bahar",
  red: "Red",
  black: "Black",
  even: "Even",
  odd: "Odd",
  low: "1 to 18",
  high: "19 to 36",
  small: "Small",
  big: "Big",
  any_triple: "Any triple",
  ante: "Ante",
  pair_plus: "Pair Plus",
};
const ORDINAL = ["", "1st", "2nd", "3rd"];

export function sideText(side: Side): string {
  if (typeof side === "string") return SIDE_TEXT[side];
  if ("straight" in side) return String(side.straight);
  if ("dozen" in side) return `${ORDINAL[side.dozen]} dozen`;
  if ("column" in side) return `${ORDINAL[side.column]} column`;
  if ("total" in side) return `Total ${side.total}`;
  if ("single" in side) return `Any ${side.single}`;
  if ("double" in side) return `Double ${side.double}`;
  if ("triple" in side) return `Triple ${side.triple}`;
  return "combo" in side ? side.combo.join(" and ") : side.roll.join(", ");
}

export const sameSide = (a: Side, b: Side) => sideText(a) === sideText(b);

const REDS = new Set([1, 3, 5, 7, 9, 12, 14, 16, 18, 19, 21, 23, 25, 27, 30, 32, 34, 36]);
export const pocketColor = (n: number) => (n === 0 ? "green" : REDS.has(n) ? "red" : "black");

/** What came up, in words. */
export function winnerText(side: Side): string {
  return typeof side === "object" && "straight" in side
    ? `${side.straight} ${pocketColor(side.straight)}`
    : sideText(side);
}

export const POKER_HAND_TEXT: Record<PokerHand, string> = {
  high_card: "High card",
  pair: "Pair",
  flush: "Flush",
  straight: "Straight",
  trips: "Three of a kind",
  straight_flush: "Straight flush",
};

/** Whether a stake wins with these dice; mirrors `dice_cover` in `coup-core`. */
export function diceCover(side: Side, dice: Dice): boolean {
  const sum = dice[0] + dice[1] + dice[2];
  const showing = (n: number) => dice.filter((d) => d === n).length;
  const triple = showing(dice[0]) === 3;
  if (side === "small") return !triple && sum <= 10;
  if (side === "big") return !triple && sum >= 11;
  if (side === "any_triple") return triple;
  if (typeof side === "string") return false;
  if ("total" in side) return sum === side.total;
  if ("single" in side) return showing(side.single) >= 1;
  if ("double" in side) return showing(side.double) >= 2;
  if ("triple" in side) return showing(side.triple) === 3;
  return "combo" in side && side.combo.every((n) => showing(n) >= 1);
}

/** Whether a stake wins when the ball lands on `n`; mirrors `covers` in `coup-core`. */
export function covers(side: Side, n: number): boolean {
  if (typeof side === "object" && "straight" in side) return side.straight === n;
  if (n === 0) return false;
  if (typeof side === "object") {
    if (!("dozen" in side || "column" in side)) return false;
    return "dozen" in side ? Math.ceil(n / 12) === side.dozen : ((n - 1) % 3) + 1 === side.column;
  }
  switch (side) {
    case "red":
    case "black":
      return pocketColor(n) === side;
    case "even":
      return n % 2 === 0;
    case "odd":
      return n % 2 === 1;
    case "low":
      return n <= 18;
    case "high":
      return n > 18;
    default:
      return false;
  }
}

/** What Sic Bo pays on a total, from 4 to 10; 11 to 17 mirror them. */
const TOTAL_PAYS = [60, 30, 17, 12, 8, 6, 6];

/** What a win pays on top of the stake; mirrors `winnings` in `coup-core`. */
export function winnings(side: Side, bet: number): number {
  if (typeof side === "object") {
    if ("straight" in side) return bet * 35;
    if ("total" in side) return bet * TOTAL_PAYS[Math.min(side.total, 21 - side.total) - 4];
    if ("double" in side) return bet * 10;
    if ("triple" in side) return bet * 180;
    if ("combo" in side) return bet * 5;
    return "single" in side ? bet : bet * 2;
  }
  if (side === "any_triple") return bet * 30;
  if (side === "tie") return bet * 8;
  if (side === "banker") return Math.floor((bet * 95) / 100);
  return side === "andar" ? Math.floor((bet * 90) / 100) : bet;
}
