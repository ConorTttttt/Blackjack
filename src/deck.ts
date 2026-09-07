/**
 * Pure Blackjack rules: the canonical 52-card deck, hand values, the dealer's
 * fixed drawing policy, and round settlement. No crypto, no network.
 */

export const RANKS = [
  "A", "2", "3", "4", "5", "6", "7", "8", "9", "10", "J", "Q", "K",
] as const;
export const SUITS = ["C", "D", "H", "S"] as const;

export type Rank = (typeof RANKS)[number];
export type Suit = (typeof SUITS)[number];

export type Card = { rank: Rank; suit: Suit };

export const DECK_SIZE = RANKS.length * SUITS.length; // 52

/** House rule: the dealer stands on every 17, soft ones included. */
export const DEALER_STANDS_AT = 17;

/** Blackjack pays 3:2. A 10-chip bet returns 15 on a natural. */
export function blackjackPayout(bet: number): number {
  return Math.floor((bet * 3) / 2);
}

/** Card `i` of the canonical, unshuffled deck. */
export function cardAt(index: number): Card {
  const rank = RANKS[index % RANKS.length]!;
  const suit = SUITS[Math.floor(index / RANKS.length)]!;
  return { rank, suit };
}

/** The 52 cards in canonical order. */
export function canonicalDeck(): Card[] {
  return Array.from({ length: DECK_SIZE }, (_, i) => cardAt(i));
}

export function rankByte(rank: Rank): number {
  return RANKS.indexOf(rank);
}
export function suitByte(suit: Suit): number {
  return SUITS.indexOf(suit);
}

export function isRank(v: unknown): v is Rank {
  return typeof v === "string" && (RANKS as readonly string[]).includes(v);
}
export function isSuit(v: unknown): v is Suit {
  return typeof v === "string" && (SUITS as readonly string[]).includes(v);
}
export function isCard(v: unknown): v is Card {
  return (
    typeof v === "object" &&
    v !== null &&
    isRank((v as Card).rank) &&
    isSuit((v as Card).suit)
  );
}

export function sameCard(a: Card, b: Card): boolean {
  return a.rank === b.rank && a.suit === b.suit;
}

/** A legal deck is exactly one of each of the 52 rank/suit pairs. */
export function isLegalDeck(cards: Card[]): boolean {
  if (cards.length !== DECK_SIZE) return false;
  const seen = new Set<string>();
  for (const c of cards) {
    if (!isCard(c)) return false;
    const key = `${c.rank}${c.suit}`;
    if (seen.has(key)) return false;
    seen.add(key);
  }
  return true;
}

export type HandValue = {
  /** Best total not exceeding 21 where possible, else the minimum bust total. */
  total: number;
  /** True while an ace is still counted as 11. */
  soft: boolean;
  bust: boolean;
};

/** The blackjack value of a hand, demoting aces from 11 to 1 as needed. */
export function handValue(cards: Card[]): HandValue {
  let total = 0;
  let aces = 0;
  for (const { rank } of cards) {
    if (rank === "A") {
      aces++;
      total += 11;
    } else if (rank === "K" || rank === "Q" || rank === "J" || rank === "10") {
      total += 10;
    } else {
      total += Number(rank);
    }
  }
  while (total > 21 && aces > 0) {
    total -= 10;
    aces--;
  }
  return { total, soft: aces > 0, bust: total > 21 };
}

/** A natural: 21 on the first two cards. */
export function isBlackjack(cards: Card[]): boolean {
  return cards.length === 2 && handValue(cards).total === 21;
}

/** Whether the dealer must take another card given the hand it holds. */
export function dealerMustHit(cards: Card[]): boolean {
  const { total } = handValue(cards);
  return total < DEALER_STANDS_AT;
}

export type Outcome =
  | "player_blackjack"
  | "player_win"
  | "dealer_bust"
  | "push"
  | "dealer_win"
  | "player_bust";

export type Settlement = { outcome: Outcome; playerTotal: number; dealerTotal: number; delta: number };

/**
 * Settle a finished round. `bet` is the amount actually at risk — already
 * doubled if the player doubled down. `delta` is the player's chip change.
 */
export function settleRound(
  playerCards: Card[],
  dealerCards: Card[],
  bet: number,
): Settlement {
  const player = handValue(playerCards);
  const dealer = handValue(dealerCards);
  const playerNatural = isBlackjack(playerCards);
  const dealerNatural = isBlackjack(dealerCards);
  const totals = { playerTotal: player.total, dealerTotal: dealer.total };

  if (playerNatural && dealerNatural) {
    return { outcome: "push", ...totals, delta: 0 };
  }
  if (playerNatural) {
    return { outcome: "player_blackjack", ...totals, delta: blackjackPayout(bet) };
  }
  if (player.bust) {
    return { outcome: "player_bust", ...totals, delta: -bet };
  }
  if (dealerNatural) {
    return { outcome: "dealer_win", ...totals, delta: -bet };
  }
  if (dealer.bust) {
    return { outcome: "dealer_bust", ...totals, delta: bet };
  }
  if (player.total > dealer.total) {
    return { outcome: "player_win", ...totals, delta: bet };
  }
  if (player.total < dealer.total) {
    return { outcome: "dealer_win", ...totals, delta: -bet };
  }
  return { outcome: "push", ...totals, delta: 0 };
}

/** A Fisher–Yates shuffle of the canonical deck using the supplied RNG. */
export function shuffledDeck(rng: () => number = Math.random): Card[] {
  const deck = canonicalDeck();
  for (let i = deck.length - 1; i > 0; i--) {
    const j = Math.floor(rng() * (i + 1));
    [deck[i], deck[j]] = [deck[j]!, deck[i]!];
  }
  return deck;
}

/** "A" of "S" -> "A♠". Cosmetic only. */
const PIPS: Record<Suit, string> = { C: "♣", D: "♦", H: "♥", S: "♠" };
export function cardLabel(card: Card): string {
  return `${card.rank}${PIPS[card.suit]}`;
}
