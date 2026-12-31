/**
 * The obligations each seat has to the protocol, independent of any UI.
 *
 * The dealer's duties are entirely mechanical — seal a shoe, deal the opening
 * four, feed the player cards as they hit, reveal the hole and draw to 17,
 * settle, reveal the shoe — so a dealer needs no strategy and no prompts; it
 * just `react()`s to the blob set. The player's duties are to bet and to act;
 * a UI supplies those, or a strategy callback does.
 */

import type {
  Bet,
  Deal,
  GameOpen,
  Leave,
  PlayerAction,
  PlayerActionKind,
  RoundResult,
  ShoeCommit,
  ShoeReveal,
} from "./blob-types.js";
import { isDeal, isGameOpen } from "./blob-types.js";
import { randomInt, randomSalt, verifyBlobSignature } from "./crypto.js";
import { buildShoeTree, cardProof, type ShoeTree } from "./deck-commit.js";
import {
  DEALER_STANDS_AT,
  DECK_SIZE,
  dealerMustHit,
  handValue,
  isBlackjack,
  settleRound,
  shuffledDeck,
} from "./deck.js";
import {
  OPENING_DEALS,
  SEQ_DEALER_HOLE,
  SEQ_DEALER_UP,
  SEQ_PLAYER_A,
  SEQ_PLAYER_B,
  buildTableState,
  type TableState,
} from "./game-state.js";
import { loadShoe, saveShoe, type SealedShoe } from "./secret-store.js";
import type { TableClient } from "./peerkit-client.js";

export type EngineEvents = {
  onRoundSettled?: (round: number, state: TableState) => void;
  onIssue?: (issue: string) => void;
  onClosed?: (reason: string) => void;
};

export type PlayerStrategy = (state: TableState) => PlayerActionKind | null;

export type TableConfig = { startingChips: number; minBet: number; maxBet: number };

export type EngineOptions = {
  /** Which seat this engine drives. Needed before `game_open` fixes the roles. */
  role: "dealer" | "player";
  /** Dealer only: this seat authors `game_open` once a player connects. */
  isCreator?: boolean;
  /** Dealer + creator: the stakes to open the table with. */
  tableConfig?: TableConfig;
  /** Player only: flat bet placed automatically each round. */
  autoBet?: number;
  /** Player only: decides each move when it is the player's turn. */
  strategy?: PlayerStrategy;
  /** Dealer only: where per-round sealed shoes are written. */
  shoePathFor?: (round: number) => string;
};

export class TableEngine {
  private readonly shoes = new Map<number, { shoe: SealedShoe; tree: ShoeTree }>();
  private reacting = false;
  private pendingBet: number | null = null;
  private lastSettled = -1;
  private announcedClosed = false;
  private announcedIssues = new Set<string>();
  /** The dealer this seat plays with, once known; later claims are ignored. */
  private dealerId: string | null = null;

  constructor(
    private readonly client: TableClient,
    private readonly gameId: string,
    private readonly opts: EngineOptions,
    private readonly events: EngineEvents = {},
  ) {
    if (opts.autoBet !== undefined) this.pendingBet = opts.autoBet;
  }

  /** The seat this engine drives, fixed at construction. */
  get role(): "dealer" | "player" {
    return this.opts.role;
  }

  state(): TableState {
    const me = this.client.agentId;
    const blobs = this.client.getBlobs();
    if (this.opts.role === "dealer") this.dealerId = me;
    this.dealerId ??=
      blobs.find(
        (b) =>
          isGameOpen(b) && b.agentId === b.dealerId && b.playerId === me && verifyBlobSignature(b),
      )?.agentId ?? null;
    return buildTableState(this.gameId, me, blobs, this.dealerId);
  }

  /** Player: queue a wager for the current betting round. */
  placeBet(amount: number): { ok: true } | { ok: false; reason: string } {
    const s = this.state();
    if (this.opts.role !== "player") return { ok: false, reason: "only the player bets" };
    if (s.phase !== "betting") return { ok: false, reason: "not a betting round right now" };
    if (this.missingOwnBet(s)) return { ok: false, reason: "you already bet this round" };
    if (amount < s.minBet || amount > s.maxBet) {
      return { ok: false, reason: `bet must be between ${s.minBet} and ${s.maxBet}` };
    }
    if (amount > s.balance) return { ok: false, reason: `you only have ${s.balance} chips` };
    this.pendingBet = amount;
    this.react();
    return { ok: true };
  }

  hit() {
    return this.act("hit");
  }
  stand() {
    return this.act("stand");
  }
  double() {
    return this.act("double");
  }

  private act(action: PlayerActionKind): { ok: true } | { ok: false; reason: string } {
    const s = this.state();
    if (this.opts.role !== "player") return { ok: false, reason: "only the player acts" };
    if (s.phase !== "player_turn") return { ok: false, reason: "not your turn" };
    if (!s.active?.needsPlayerDecision) return { ok: false, reason: "wait for your card" };
    if (action === "double" && (s.active?.playerCards.length ?? 0) !== 2) {
      return { ok: false, reason: "you can only double on your first two cards" };
    }
    if (action === "double" && (s.active?.bet ?? 0) * 2 > s.balance) {
      return { ok: false, reason: "not enough chips to double" };
    }
    this.publishAction(s, action);
    this.react();
    return { ok: true };
  }

  /** Either seat: end the table once the round in progress has settled. */
  leave(): void {
    const s = this.state();
    if (s.closed) return;
    this.client.publish<Leave>({
      type: "leave",
      gameId: this.gameId,
      agentId: this.client.agentId,
      afterRound: s.round,
      timestamp: Date.now(),
    });
    this.react();
  }

  /**
   * Do everything the current blob set obliges. Publishing updates the local
   * index synchronously, so this loops until the blob set settles.
   */
  react(): void {
    if (this.reacting) return;
    this.reacting = true;
    try {
      for (let guard = 0; guard < 200; guard++) {
        const before = this.client.getBlobs().length;
        const s = this.state();

        this.announce(s);
        if (s.closed) return;

        // Before `game_open` fixes the seats, `s.role` is still "observer";
        // fall back to the configured role so the dealer can open the table.
        const role = this.opts.role;
        if (role === "dealer") this.dealerReact(s);
        else if (role === "player") this.playerReact(s);

        if (this.client.getBlobs().length === before) return;
      }
    } finally {
      this.reacting = false;
    }
  }

  // ---------------------------------------------------------------- dealer

  private dealerReact(s: TableState): void {
    if (s.open === null) {
      // The creator dealer names the seats once a player has connected.
      if (!this.opts.isCreator || !this.opts.tableConfig) return;
      const playerId = this.client.connectedAgents()[0];
      if (!playerId) return;
      const cfg = this.opts.tableConfig;
      this.client.publish<GameOpen>({
        type: "game_open",
        gameId: this.gameId,
        agentId: this.client.agentId,
        dealerId: this.client.agentId,
        playerId,
        startingChips: cfg.startingChips,
        minBet: cfg.minBet,
        maxBet: cfg.maxBet,
        timestamp: Date.now(),
      });
      return;
    }

    const round = s.round;
    const active = s.active;

    // Start the first round, or the next one after a reveal.
    if (active === null) {
      this.commitShoe(round);
      return;
    }
    if (active.phase === "settled") {
      if (!active.shoeRevealed) {
        this.revealShoe(active.round);
      } else if (!s.closed) {
        this.commitShoe(active.round + 1);
      }
      return;
    }

    const blobs = this.client.getBlobs();
    const shoe = this.shoeFor(round);
    if (!shoe) return; // can't deal without the sealed shoe
    const cut = active.cutOffset;
    if (cut === null) return;

    const dealsBySeq = new Set(
      blobs
        .filter(isDeal)
        .filter((d) => d.agentId === this.client.agentId && d.round === round)
        .filter((d) => d.card !== undefined)
        .map((d) => d.seq),
    );
    const holeMarked = blobs
      .filter(isDeal)
      .some((d) => d.round === round && d.seq === SEQ_DEALER_HOLE);

    if (active.phase === "dealing") {
      for (const seq of [SEQ_PLAYER_A, SEQ_DEALER_UP, SEQ_PLAYER_B]) {
        if (!dealsBySeq.has(seq)) this.dealCard(round, seq, cut, shoe.tree, true);
      }
      if (!holeMarked) this.dealCard(round, SEQ_DEALER_HOLE, cut, shoe.tree, false);
      return;
    }

    if (active.phase === "player_turn") {
      // Only deal when the player has actually asked for a card and is waiting
      // on it — never pre-deal a card the player has not hit for.
      if (active.needsPlayerDecision) return;
      const dealt = active.playerCards.length - 2; // player cards past the opening
      const seq = OPENING_DEALS + dealt;
      if (!dealsBySeq.has(seq)) this.dealCard(round, seq, cut, shoe.tree, true);
      return;
    }

    if (active.phase === "dealer_turn") {
      if (!active.holeRevealed) {
        this.dealCard(round, SEQ_DEALER_HOLE, cut, shoe.tree, true);
        return;
      }
      if (dealerMustHit(active.dealerCards)) {
        const playerExtra = active.playerCards.length - 2;
        const dealerExtra = active.dealerCards.length - 2;
        const seq = OPENING_DEALS + playerExtra + dealerExtra;
        if (!dealsBySeq.has(seq)) this.dealCard(round, seq, cut, shoe.tree, true);
      }
      return;
    }

    if (active.phase === "awaiting_result") {
      const s2 = settleRound(active.playerCards, active.dealerCards, active.amountAtRisk);
      this.client.publish<RoundResult>({
        type: "round_result",
        gameId: this.gameId,
        agentId: this.client.agentId,
        round: active.round,
        outcome: s2.outcome,
        playerTotal: s2.playerTotal,
        dealerTotal: s2.dealerTotal,
        delta: s2.delta,
        timestamp: Date.now(),
      });
      return;
    }
  }

  private commitShoe(round: number): void {
    if (this.shoes.has(round)) {
      const existing = this.state().rounds.find((r) => r.round === round);
      if (existing?.merkleRoot) return;
    }
    const cards = shuffledDeck();
    const salt = randomSalt();
    const tree = buildShoeTree(cards, salt);
    const shoe: SealedShoe = { cards, salt };
    this.shoes.set(round, { shoe, tree });
    const path = this.opts.shoePathFor?.(round);
    if (path) void saveShoe(path, shoe).catch(() => undefined);
    this.client.publish<ShoeCommit>({
      type: "shoe_commit",
      gameId: this.gameId,
      agentId: this.client.agentId,
      round,
      merkleRoot: tree.root,
      deckCount: DECK_SIZE,
      timestamp: Date.now(),
    });
  }

  private revealShoe(round: number): void {
    const shoe = this.shoeFor(round);
    if (!shoe) return;
    this.client.publish<ShoeReveal>({
      type: "shoe_reveal",
      gameId: this.gameId,
      agentId: this.client.agentId,
      round,
      cards: shoe.shoe.cards,
      salt: shoe.shoe.salt,
      timestamp: Date.now(),
    });
  }

  private dealCard(
    round: number,
    seq: number,
    cut: number,
    tree: ShoeTree,
    faceUp: boolean,
  ): void {
    const dealIndex = (seq + cut) % DECK_SIZE;
    const base = {
      type: "deal" as const,
      gameId: this.gameId,
      agentId: this.client.agentId,
      round,
      seq,
      dealIndex,
      timestamp: Date.now(),
    };
    if (faceUp) {
      this.client.publish<Deal>({
        ...base,
        card: tree.cards[dealIndex]!,
        proof: cardProof(tree, dealIndex),
      });
    } else {
      this.client.publish<Deal>(base);
    }
  }

  private shoeFor(round: number): { shoe: SealedShoe; tree: ShoeTree } | null {
    const held = this.shoes.get(round);
    if (held) return held;
    const path = this.opts.shoePathFor?.(round);
    if (!path) return null;
    // Synchronous reload path is best-effort; loadShoe is async, so a restarted
    // dealer primes this via `primeShoes()` before reacting.
    return null;
  }

  /** Reload any sealed shoes this dealer has already committed, after a restart. */
  async primeShoes(): Promise<void> {
    if (!this.opts.shoePathFor) return;
    const committed = this.state().rounds.filter((r) => r.merkleRoot);
    for (const r of committed) {
      if (this.shoes.has(r.round)) continue;
      const shoe = await loadShoe(this.opts.shoePathFor(r.round));
      if (shoe) this.shoes.set(r.round, { shoe, tree: buildShoeTree(shoe.cards, shoe.salt) });
    }
  }

  // ---------------------------------------------------------------- player

  private playerReact(s: TableState): void {
    if (s.phase === "betting" && this.pendingBet !== null && !this.missingOwnBet(s)) {
      const amount = this.pendingBet;
      if (amount >= s.minBet && amount <= s.maxBet && amount <= s.balance) {
        this.client.publish<Bet>({
          type: "bet",
          gameId: this.gameId,
          agentId: this.client.agentId,
          round: s.round,
          amount,
          cutOffset: randomInt(DECK_SIZE),
          timestamp: Date.now(),
        });
        if (this.opts.autoBet === undefined) this.pendingBet = null;
      }
      return;
    }

    if (s.phase === "player_turn" && s.active?.needsPlayerDecision && this.opts.strategy) {
      const move = this.opts.strategy(s);
      if (move) this.publishAction(s, move);
      return;
    }
  }

  /**
   * The dealer has dealt, so I bet on this round and have since lost the record
   * of it (a restart). Betting again would contradict the first bet.
   */
  private missingOwnBet(s: TableState): boolean {
    return this.client
      .getBlobs()
      .some((b) => isDeal(b) && b.agentId === s.dealerId && b.round === s.round);
  }

  private publishAction(s: TableState, action: PlayerActionKind): void {
    const round = s.round;
    // The next step index is whatever the replay has already accepted, so a
    // duplicate delivery or a stale call cannot open a gap or double up.
    const step = s.active?.actionsSeen ?? 0;
    this.client.publish<PlayerAction>({
      type: "player_action",
      gameId: this.gameId,
      agentId: this.client.agentId,
      round,
      step,
      action,
      timestamp: Date.now(),
    });
  }

  // ---------------------------------------------------------------- events

  private announce(s: TableState): void {
    for (const issue of s.issues) {
      if (this.announcedIssues.has(issue)) continue;
      this.announcedIssues.add(issue);
      this.events.onIssue?.(issue);
    }
    const settled = s.rounds.filter((r) => r.phase === "settled");
    for (const r of settled) {
      if (r.round <= this.lastSettled) continue;
      this.lastSettled = r.round;
      this.events.onRoundSettled?.(r.round, s);
    }
    if (s.closed && !this.announcedClosed) {
      this.announcedClosed = true;
      this.events.onClosed?.(s.closedReason ?? "table closed");
    }
  }
}

/** A cautious basic-strategy-ish bot: hit below 17, stand otherwise. */
export function simpleStrategy(state: TableState): PlayerActionKind | null {
  const hand = state.active?.playerCards ?? [];
  if (hand.length === 0) return null;
  const { total } = handValue(hand);
  if (isBlackjack(hand)) return "stand";
  return total < DEALER_STANDS_AT ? "hit" : "stand";
}
