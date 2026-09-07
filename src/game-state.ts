/**
 * Rebuilds the whole table from the blobs held locally.
 *
 * Peerkit gives no ordering guarantee and no structure above raw bytes, so the
 * app derives its own: every blob is signature-checked, then rounds are
 * replayed in order. The result is a pure function of the blob set, so both
 * peers reach the same state from the same blobs regardless of arrival order.
 *
 * Two layers of checking, mirroring the Battleship project this is modelled on:
 *
 *  - **during play** — every face-up `deal` must open its sealed leaf and sit
 *    at the sealed index `(seq + cutOffset) % deckCount`; a `round_result` must
 *    match a replay of the round. A lie here is caught on the blob that carries
 *    it.
 *  - **at `shoe_reveal`** — the revealed shoe must rebuild the committed root,
 *    be a legal 52-card deck, and contain exactly the cards that were dealt.
 *    This is what a per-card proof cannot show: an illegal shoe composition, or
 *    a card quietly dealt from the wrong place that happened to carry a valid
 *    proof for that wrong place.
 */

import type {
  Bet,
  Deal,
  GameBlob,
  GameOpen,
  Leave,
  Outcome,
  PlayerAction,
  RoundResult,
  ShoeCommit,
  ShoeReveal,
} from "./blob-types.js";
import {
  isBet,
  isDeal,
  isGameBlob,
  isGameOpen,
  isLeave,
  isPlayerAction,
  isRoundResult,
  isShoeCommit,
  isShoeReveal,
} from "./blob-types.js";
import { verifyBlobSignature } from "./crypto.js";
import { verifyCardProof, revealMatchesRoot } from "./deck-commit.js";
import type { Card } from "./deck.js";
import {
  DECK_SIZE,
  dealerMustHit,
  handValue,
  isBlackjack,
  isLegalDeck,
  sameCard,
  settleRound,
} from "./deck.js";

export const OPENING_DEALS = 4; // player, dealer-up, player, dealer-hole
export const SEQ_PLAYER_A = 0;
export const SEQ_DEALER_UP = 1;
export const SEQ_PLAYER_B = 2;
export const SEQ_DEALER_HOLE = 3;

export type RoundPhase =
  | "betting"
  | "dealing"
  | "player_turn"
  | "dealer_turn"
  | "awaiting_result"
  | "settled";

export type RoundView = {
  round: number;
  phase: RoundPhase;
  bet: number | null;
  amountAtRisk: number;
  doubled: boolean;
  cutOffset: number | null;
  merkleRoot: string | null;
  playerCards: Card[];
  dealerCards: Card[];
  holeRevealed: boolean;
  playerTotal: number;
  dealerTotal: number;
  /** Recomputed settlement — the source of truth, not the dealer's report. */
  outcome: Outcome | null;
  delta: number | null;
  reportedResult: RoundResult | null;
  shoeRevealed: boolean;
  auditClean: boolean;
  /** Player actions already accepted into the gap-free prefix; the next step index. */
  actionsSeen: number;
  /**
   * True only when the table is genuinely waiting on the player to choose a
   * move — not when it is waiting on the dealer to hand over a card the player
   * has already asked for. A driver must not publish a new action otherwise.
   */
  needsPlayerDecision: boolean;
};

export type TablePhase =
  | "waiting_for_open"
  | "betting"
  | "dealing"
  | "player_turn"
  | "dealer_turn"
  | "awaiting_result"
  | "round_over"
  | "closed";

export type Role = "dealer" | "player" | "observer";

export type TableState = {
  gameId: string;
  myAgentId: string;
  role: Role;
  dealerId: string | null;
  playerId: string | null;
  opponentId: string | null;
  open: GameOpen | null;
  startingChips: number;
  minBet: number;
  maxBet: number;
  /** The player's chip balance after every settled round. */
  balance: number;
  /** Highest round index that has a shoe commitment. */
  round: number;
  phase: TablePhase;
  rounds: RoundView[];
  active: RoundView | null;
  /** Player only: the table is waiting on my bet or my move. */
  myTurn: boolean;
  closed: boolean;
  closedReason: string | null;
  issues: string[];
};

export function decodeBlob(bytes: Uint8Array): GameBlob | null {
  try {
    const parsed: unknown = JSON.parse(new TextDecoder().decode(bytes));
    return isGameBlob(parsed) ? parsed : null;
  } catch {
    return null;
  }
}

const byTs = (a: { timestamp: number }, b: { timestamp: number }) =>
  a.timestamp - b.timestamp;

export function buildTableState(
  gameId: string,
  myAgentId: string,
  allBlobs: unknown[],
): TableState {
  const issues: string[] = [];

  // 1. Keep only well-formed, correctly signed blobs for this game.
  const blobs: GameBlob[] = [];
  for (const candidate of allBlobs) {
    if (!isGameBlob(candidate)) continue;
    if (candidate.gameId !== gameId) continue;
    if (!verifyBlobSignature(candidate)) {
      issues.push(`rejected a ${candidate.type} blob from ${short(candidate.agentId)}: bad signature`);
      continue;
    }
    blobs.push(candidate);
  }

  // 2. The table is defined by the dealer's game_open. A second, different one
  //    is a dispute, not a tie to break.
  const opens = blobs.filter(isGameOpen).sort(byTs);
  const open = opens[0] ?? null;
  if (opens.length > 1 && !opens.every((o) => sameOpen(o, opens[0]!))) {
    issues.push("CHEAT: more than one differing game_open; using the earliest");
  }

  const base: TableState = {
    gameId,
    myAgentId,
    role: "observer",
    dealerId: open?.dealerId ?? null,
    playerId: open?.playerId ?? null,
    opponentId: null,
    open,
    startingChips: open?.startingChips ?? 0,
    minBet: open?.minBet ?? 0,
    maxBet: open?.maxBet ?? 0,
    balance: open?.startingChips ?? 0,
    round: 0,
    phase: "waiting_for_open",
    rounds: [],
    active: null,
    myTurn: false,
    closed: false,
    closedReason: null,
    issues,
  };

  if (open === null) return base;

  base.role =
    myAgentId === open.dealerId
      ? "dealer"
      : myAgentId === open.playerId
        ? "player"
        : "observer";
  base.opponentId =
    base.role === "dealer" ? open.playerId : base.role === "player" ? open.dealerId : null;

  const dealer = open.dealerId;
  const player = open.playerId;
  const players = new Set([dealer, player]);
  const forGame = <T extends GameBlob>(list: T[]) =>
    list.filter((b) => players.has(b.agentId));

  // 3. Bucket everything by round.
  const commits = forGame(blobs.filter(isShoeCommit)).filter((c) => c.agentId === dealer);
  const bets = forGame(blobs.filter(isBet)).filter((b) => b.agentId === player);
  const deals = forGame(blobs.filter(isDeal)).filter((d) => d.agentId === dealer);
  const actions = forGame(blobs.filter(isPlayerAction)).filter((a) => a.agentId === player);
  const results = forGame(blobs.filter(isRoundResult)).filter((r) => r.agentId === dealer);
  const reveals = forGame(blobs.filter(isShoeReveal)).filter((r) => r.agentId === dealer);
  const leaves = forGame(blobs.filter(isLeave));

  const maxCommittedRound = commits.reduce((m, c) => Math.max(m, c.round), -1);
  base.round = Math.max(0, maxCommittedRound);

  // 4. Replay each committed round in order, threading the balance through.
  let balance = open.startingChips;
  let closedReason: string | null = null;

  for (let r = 0; r <= maxCommittedRound && closedReason === null; r++) {
    const view = replayRound({
      round: r,
      dealer,
      player,
      minBet: open.minBet,
      maxBet: open.maxBet,
      balanceBefore: balance,
      commits: commits.filter((c) => c.round === r),
      bet: earliest(bets.filter((b) => b.round === r)),
      deals: deals.filter((d) => d.round === r),
      actions: actions.filter((a) => a.round === r),
      result: earliest(results.filter((x) => x.round === r)),
      reveal: earliest(reveals.filter((x) => x.round === r)),
      issues,
    });
    base.rounds.push(view);
    base.active = view;

    if (view.phase === "settled") {
      balance += view.delta ?? 0;
      const leftHere = leaves.find((l) => l.afterRound === r);
      if (leftHere) {
        closedReason = `${short(leftHere.agentId)} left the table after round ${r}`;
      } else if (balance < open.minBet) {
        closedReason = `player is out of chips (${balance} < min bet ${open.minBet})`;
      }
    }
  }

  base.balance = balance;

  if (closedReason !== null) {
    base.closed = true;
    base.closedReason = closedReason;
    base.phase = "closed";
    base.myTurn = false;
    return base;
  }

  // 5. Map the active round's phase onto the table, and work out whose move it is.
  const active = base.active;
  if (active === null || active.phase === "settled") {
    base.phase = "round_over"; // dealer owes the next shoe_commit
  } else {
    base.phase = active.phase;
  }

  if (base.role === "player") {
    base.myTurn =
      base.phase === "betting" ||
      base.phase === "player_turn";
  }

  return base;
}

type RoundCtx = {
  round: number;
  dealer: string;
  player: string;
  minBet: number;
  maxBet: number;
  balanceBefore: number;
  commits: ShoeCommit[];
  bet: Bet | undefined;
  deals: Deal[];
  actions: PlayerAction[];
  result: RoundResult | undefined;
  reveal: ShoeReveal | undefined;
  issues: string[];
};

function replayRound(ctx: RoundCtx): RoundView {
  const { round, issues } = ctx;
  const empty: RoundView = {
    round,
    phase: "betting",
    bet: null,
    amountAtRisk: 0,
    doubled: false,
    cutOffset: null,
    merkleRoot: null,
    playerCards: [],
    dealerCards: [],
    holeRevealed: false,
    playerTotal: 0,
    dealerTotal: 0,
    outcome: null,
    delta: null,
    reportedResult: null,
    shoeRevealed: false,
    auditClean: true,
    actionsSeen: 0,
    needsPlayerDecision: false,
  };

  // --- commitment ---------------------------------------------------------
  const distinctRoots = [...new Set(ctx.commits.map((c) => c.merkleRoot))];
  if (distinctRoots.length === 0) return empty;
  if (distinctRoots.length > 1) {
    issues.push(`CHEAT: dealer published ${distinctRoots.length} shoe commitments for round ${round}`);
    return empty;
  }
  const commit = ctx.commits.slice().sort(byTs)[0]!;
  const root = commit.merkleRoot;
  const deckCount = commit.deckCount;
  empty.merkleRoot = root;
  if (deckCount !== DECK_SIZE) {
    issues.push(`CHEAT: round ${round} shoe commitment declares ${deckCount} cards, not ${DECK_SIZE}`);
  }

  // --- shoe reveal: the root rebuild and legal-deck check run the moment a
  //     reveal exists, whatever phase the round reached. The per-card check
  //     against what was actually dealt happens once the deals are indexed.
  const compositionClean = auditRevealComposition(ctx, root, issues);
  empty.shoeRevealed = ctx.reveal !== undefined;
  empty.auditClean = compositionClean;

  // --- bet ---------------------------------------------------------------
  if (!ctx.bet) return empty;
  const bet = ctx.bet;
  if (bet.amount < ctx.minBet || bet.amount > ctx.maxBet) {
    issues.push(`round ${round}: bet ${bet.amount} is outside [${ctx.minBet}, ${ctx.maxBet}] (ignored)`);
    return empty;
  }
  if (bet.amount > ctx.balanceBefore) {
    issues.push(`round ${round}: bet ${bet.amount} exceeds the player's ${ctx.balanceBefore} chips (ignored)`);
    return empty;
  }
  if (bet.cutOffset < 0 || bet.cutOffset >= deckCount) {
    issues.push(`round ${round}: cut offset ${bet.cutOffset} is out of range (ignored)`);
    return empty;
  }
  const cut = bet.cutOffset;
  const view: RoundView = {
    ...empty,
    bet: bet.amount,
    amountAtRisk: bet.amount,
    cutOffset: cut,
    phase: "dealing",
  };

  // --- deals: verify proofs and sealed positions, index the face-up cards -
  const faceUp = new Map<number, Card>();
  const seenSeq = new Set<number>();
  for (const deal of ctx.deals.slice().sort((a, b) => a.seq - b.seq || a.timestamp - b.timestamp)) {
    if (deal.card === undefined || deal.proof === undefined) continue; // face-down marker
    const expectIndex = (deal.seq + cut) % deckCount;
    if (deal.dealIndex !== expectIndex) {
      issues.push(
        `CHEAT: round ${round} deal ${deal.seq} came from sealed index ${deal.dealIndex}, expected ${expectIndex}`,
      );
      continue;
    }
    if (!verifyCardProof(root, deal.dealIndex, deal.card, deal.proof)) {
      issues.push(`CHEAT: round ${round} deal ${deal.seq} is not backed by the shoe commitment`);
      continue;
    }
    const prior = faceUp.get(deal.seq);
    if (prior && !sameCard(prior, deal.card)) {
      issues.push(`CHEAT: round ${round} has two different cards for deal ${deal.seq}`);
      continue;
    }
    faceUp.set(deal.seq, deal.card);
    seenSeq.add(deal.seq);
  }
  const at = (seq: number): Card | null => faceUp.get(seq) ?? null;

  // --- opening hands ---------------------------------------------------------
  const pa = at(SEQ_PLAYER_A);
  const du = at(SEQ_DEALER_UP);
  const pb = at(SEQ_PLAYER_B);
  if (!pa || !du || !pb) {
    return { ...view, phase: "dealing" };
  }
  const playerCards: Card[] = [pa, pb];
  const playerNatural = isBlackjack(playerCards);

  // --- player actions (gap-free prefix by step) ---------------------------
  const orderedActions: PlayerAction[] = [];
  {
    const byStep = new Map<number, PlayerAction>();
    for (const a of ctx.actions.slice().sort(byTs)) {
      if (!byStep.has(a.step)) byStep.set(a.step, a);
    }
    for (let s = 0; byStep.has(s); s++) orderedActions.push(byStep.get(s)!);
  }

  let nextSeq = OPENING_DEALS; // player hits draw seq 4,5,6,...
  let doubled = false;
  let playerDone = playerNatural;
  let waitingOnPlayerCard = false;

  for (const act of orderedActions) {
    if (playerDone) {
      issues.push(`round ${round}: player acted ("${act.action}") after their turn was over (ignored)`);
      break;
    }
    if (act.action === "stand") {
      playerDone = true;
      break;
    }
    // hit or double: consume the next card
    const c = at(nextSeq);
    if (!c) {
      waitingOnPlayerCard = true;
      break;
    }
    playerCards.push(c);
    nextSeq++;
    if (act.action === "double") {
      doubled = true;
      view.amountAtRisk = bet.amount * 2;
      playerDone = true;
      break;
    }
    if (handValue(playerCards).bust) {
      playerDone = true;
      break;
    }
  }

  view.playerCards = playerCards;
  view.doubled = doubled;
  view.playerTotal = handValue(playerCards).total;
  view.actionsSeen = orderedActions.length;

  if (waitingOnPlayerCard) return { ...view, phase: "player_turn", needsPlayerDecision: false };
  if (!playerDone) return { ...view, phase: "player_turn", needsPlayerDecision: true };

  // --- dealer turn -------------------------------------------------------
  const hole = at(SEQ_DEALER_HOLE);
  if (!hole) return { ...view, phase: "dealer_turn" };
  view.holeRevealed = true;
  const dealerCards: Card[] = [du, hole];
  view.dealerCards = dealerCards;
  view.dealerTotal = handValue(dealerCards).total;

  const playerBust = handValue(playerCards).bust;
  const dealerPlays = !playerBust && !playerNatural;

  let ds = nextSeq;
  if (dealerPlays) {
    while (dealerMustHit(dealerCards)) {
      const c = at(ds);
      if (!c) return { ...view, phase: "dealer_turn" };
      dealerCards.push(c);
      ds++;
    }
    if (faceUp.has(ds)) {
      issues.push(
        `CHEAT: round ${round}: dealer drew on ${handValue(dealerCards).total}, which it must stand on`,
      );
    }
  } else if (faceUp.has(ds)) {
    issues.push(
      `CHEAT: round ${round}: dealer drew a card after the player's hand was already resolved`,
    );
  }
  view.dealerCards = dealerCards;
  view.dealerTotal = handValue(dealerCards).total;

  // --- settlement ------------------------------------------------------
  const settlement = settleRound(playerCards, dealerCards, view.amountAtRisk);
  view.outcome = settlement.outcome;

  if (compositionClean) auditDealtAgainstReveal(ctx, faceUp, view, issues);

  if (!ctx.result) {
    return { ...view, phase: "awaiting_result" };
  }

  const rr = ctx.result;
  view.reportedResult = rr;
  const mismatch =
    rr.outcome !== settlement.outcome ||
    rr.delta !== settlement.delta ||
    rr.playerTotal !== settlement.playerTotal ||
    rr.dealerTotal !== settlement.dealerTotal;
  if (mismatch) {
    issues.push(
      `CHEAT: round ${round}: dealer reported ${rr.outcome} (${signed(rr.delta)}), ` +
        `replay says ${settlement.outcome} (${signed(settlement.delta)})`,
    );
  }
  // The replay is authoritative for the balance, exactly as the reported
  // result would have been had it matched.
  view.delta = settlement.delta;
  view.phase = "settled";

  return view;
}

/** Root rebuild + legal-52-card-deck check. Returns whether it is clean. */
function auditRevealComposition(ctx: RoundCtx, root: string, issues: string[]): boolean {
  if (!ctx.reveal) return true;
  const { cards, salt } = ctx.reveal;
  if (!revealMatchesRoot(cards, salt, root)) {
    issues.push(`CHEAT: round ${ctx.round} shoe reveal does not match the commitment`);
    return false;
  }
  if (!isLegalDeck(cards)) {
    issues.push(`CHEAT: round ${ctx.round} revealed shoe is not a legal 52-card deck`);
    return false;
  }
  return true;
}

/** Every face-up card dealt must be the one the revealed shoe holds at its index. */
function auditDealtAgainstReveal(
  ctx: RoundCtx,
  faceUp: Map<number, Card>,
  view: RoundView,
  issues: string[],
): void {
  if (!ctx.reveal) return;
  const { cards } = ctx.reveal;
  for (const [seq, card] of faceUp) {
    const sealed = cards[(seq + (view.cutOffset ?? 0)) % cards.length];
    if (!sealed || !sameCard(sealed, card)) {
      issues.push(
        `CHEAT: round ${ctx.round}: card dealt at ${seq} was not the one in the revealed shoe`,
      );
      view.auditClean = false;
    }
  }
}

function earliest<T extends { timestamp: number }>(list: T[]): T | undefined {
  return list.slice().sort((a, b) => a.timestamp - b.timestamp)[0];
}

function sameOpen(a: GameOpen, b: GameOpen): boolean {
  return (
    a.dealerId === b.dealerId &&
    a.playerId === b.playerId &&
    a.startingChips === b.startingChips &&
    a.minBet === b.minBet &&
    a.maxBet === b.maxBet
  );
}

function signed(n: number): string {
  return n >= 0 ? `+${n}` : `${n}`;
}

/** First 8 characters of an AgentId, for human-readable logs. */
export function short(agentId: string | null): string {
  return agentId === null ? "—" : agentId.slice(0, 8);
}

export type { Leave };
