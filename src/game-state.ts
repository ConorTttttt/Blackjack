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
 *
 * A blob's timestamp is only its author's claim, so nothing here is decided by
 * it. A seat that signs two different versions of one decision has cheated, and
 * loses more than taking the decision back could ever save.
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

/** How a round ended: on the cards, or because one seat contradicted itself. */
export type RoundOutcome = Outcome | "player_forfeit" | "dealer_forfeit";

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
  outcome: RoundOutcome | null;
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

/**
 * `dealerId` is the dealer the caller expects, if it knows: anyone on the
 * network can sign a `game_open` naming themselves.
 */
export function buildTableState(
  gameId: string,
  myAgentId: string,
  allBlobs: unknown[],
  dealerId: string | null = null,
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

  // 2. The table is defined by the dealer's own game_open.
  const opens = blobs.filter(isGameOpen).filter((o) => {
    const genuine =
      o.agentId === o.dealerId &&
      o.dealerId !== o.playerId &&
      (dealerId === null || o.dealerId === dealerId);
    if (!genuine) issues.push(`ignored a game_open from ${short(o.agentId)}, who is not the dealer`);
    return genuine;
  });
  const distinct = opens.filter((o, i) => opens.findIndex((p) => sameOpen(o, p)) === i);
  if (distinct.length > 1) {
    // Blobs arrive in any order, so "the first" is not something the seats can
    // agree on. Whichever opening is best for the player stands.
    const rest = blobs.filter((b) => !isGameOpen(b));
    const gain = (s: TableState) => s.balance - s.startingChips;
    const best = distinct
      .map((o) => buildTableState(gameId, myAgentId, [o, ...rest], dealerId))
      .reduce((a, b) => {
        const order =
          gain(b) - gain(a) ||
          b.balance - a.balance ||
          (b.open!.signature < a.open!.signature ? 1 : -1);
        return order > 0 ? b : a;
      });
    return {
      ...best,
      issues: [
        ...issues,
        ...best.issues,
        "CHEAT: more than one differing game_open; the opening best for the player stands",
      ],
      closed: true,
      closedReason: "the dealer opened the table on conflicting terms",
      phase: "closed",
      myTurn: false,
    };
  }
  const open = opens[0] ?? null;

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

  // Rounds are played in order, so a commitment past a gap counts for nothing
  // until the gap is filled.
  const committed = new Set(commits.map((c) => c.round));
  let lastRound = -1;
  while (committed.has(lastRound + 1)) lastRound++;
  base.round = Math.max(0, lastRound);
  const inRound = byRound(commits, bets, deals, actions, results, reveals);
  const lastBetRound = bets.reduce((m, b) => (b.round <= lastRound ? Math.max(m, b.round) : m), -1);

  // 4. Replay each committed round in order, threading the balance through.
  let balance = open.startingChips;
  let closedReason: string | null = null;

  for (let r = 0; r <= lastRound && closedReason === null; r++) {
    const view = replayRound({
      round: r,
      minBet: open.minBet,
      maxBet: open.maxBet,
      balanceBefore: balance,
      ...inRound(r),
      issues,
    });
    base.rounds.push(view);
    base.active = view;

    if (view.phase === "settled") {
      balance += view.delta ?? 0;
      // Nobody has left a table where a later round was bet on; otherwise a
      // leave dated back to a better balance would undo every loss since.
      const leftHere = lastBetRound > r ? undefined : leaves.find((l) => l.afterRound === r);
      if (view.outcome === "player_forfeit") {
        closedReason = `player contradicted their own move in round ${r} and forfeits their chips`;
      } else if (leftHere) {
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

type RoundBlobs = {
  commits: ShoeCommit[];
  bets: Bet[];
  deals: Deal[];
  actions: PlayerAction[];
  results: RoundResult[];
  reveals: ShoeReveal[];
};

type RoundCtx = RoundBlobs & {
  round: number;
  minBet: number;
  maxBet: number;
  balanceBefore: number;
  issues: string[];
};

/** Index each kind of blob by round, once, rather than scan them per round. */
function byRound(
  commits: ShoeCommit[],
  bets: Bet[],
  deals: Deal[],
  actions: PlayerAction[],
  results: RoundResult[],
  reveals: ShoeReveal[],
): (round: number) => RoundBlobs {
  const index = <T extends { round: number }>(list: T[]) => {
    const map = new Map<number, T[]>();
    for (const b of list) {
      const held = map.get(b.round);
      if (held) held.push(b);
      else map.set(b.round, [b]);
    }
    return (round: number) => map.get(round) ?? [];
  };
  const [c, b, d, a, x, v] = [
    index(commits), index(bets), index(deals), index(actions), index(results), index(reveals),
  ];
  return (r) => ({
    commits: c(r), bets: b(r), deals: d(r), actions: a(r), results: x(r), reveals: v(r),
  });
}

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
  const distinctRoots = new Set(ctx.commits.map((c) => `${c.merkleRoot}:${c.deckCount}`));
  const commit = ctx.commits[0];
  if (!commit) return empty;
  if (distinctRoots.size > 1) {
    issues.push(`CHEAT: dealer published ${distinctRoots.size} shoe commitments for round ${round}`);
    const staked = legalBets(ctx, DECK_SIZE);
    if (staked.length === 0) return empty;
    // Twice the stake is the most any hand could have paid.
    const amount = Math.max(...staked.map((b) => b.amount));
    return {
      ...empty,
      phase: "settled",
      bet: amount,
      amountAtRisk: amount,
      outcome: "dealer_forfeit",
      delta: amount * 2,
      shoeRevealed: ctx.reveals.length > 0,
      auditClean: false,
    };
  }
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
  empty.shoeRevealed = ctx.reveals.length > 0;
  empty.auditClean = compositionClean;

  // --- bet ---------------------------------------------------------------
  const bets = legalBets(ctx, deckCount);
  const bet = bets[0];
  if (!bet) return empty;
  if (bets.some((b) => b.amount !== bet.amount || b.cutOffset !== bet.cutOffset)) {
    issues.push(`CHEAT: player placed two different bets on round ${round}`);
    return forfeitAll(empty, ctx);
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
  for (const deal of ctx.deals.slice().sort((a, b) => a.seq - b.seq)) {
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
  let nextSeq = OPENING_DEALS; // player hits draw seq 4,5,6,...
  let doubled = false;
  let playerDone = playerNatural;
  let waitingOnPlayerCard = false;

  let step = 0;
  for (; !playerDone; step++) {
    const canDouble = playerCards.length === 2 && bet.amount * 2 <= ctx.balanceBefore;
    const chosen = new Set<PlayerAction["action"]>();
    for (const a of ctx.actions) {
      if (a.step !== step) continue;
      if (a.action === "double" && !canDouble) {
        issues.push(`round ${round}: player may not double here (ignored)`);
        continue;
      }
      chosen.add(a.action);
    }
    if (chosen.size > 1) {
      issues.push(`CHEAT: player signed two different moves for step ${step} of round ${round}`);
      return forfeitAll(view, ctx);
    }
    const [action] = chosen;
    if (action === undefined) break;
    if (action === "stand") {
      playerDone = true;
      continue;
    }
    // hit or double: consume the next card
    const c = at(nextSeq);
    if (!c) {
      waitingOnPlayerCard = true;
      step++;
      break;
    }
    playerCards.push(c);
    nextSeq++;
    if (action === "double") {
      doubled = true;
      view.amountAtRisk = bet.amount * 2;
      playerDone = true;
    } else if (handValue(playerCards).bust) {
      playerDone = true;
    }
  }
  if (playerDone && ctx.actions.some((a) => a.step >= step)) {
    issues.push(`round ${round}: player acted after their turn was over (ignored)`);
  }

  view.playerCards = playerCards;
  view.doubled = doubled;
  view.playerTotal = handValue(playerCards).total;
  view.actionsSeen = step;

  if (waitingOnPlayerCard) return { ...view, phase: "player_turn", needsPlayerDecision: false };
  if (!playerDone) {
    // A card past this point means the dealer has answered a move we do not
    // hold (this seat restarted): deciding again would contradict it.
    const answered = faceUp.has(nextSeq) || faceUp.has(SEQ_DEALER_HOLE);
    return { ...view, phase: "player_turn", needsPlayerDecision: !answered };
  }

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

  if (ctx.results.length === 0) {
    return { ...view, phase: "awaiting_result" };
  }

  view.reportedResult = ctx.results[0]!;
  for (const rr of ctx.results) {
    if (
      rr.outcome === settlement.outcome &&
      rr.delta === settlement.delta &&
      rr.playerTotal === settlement.playerTotal &&
      rr.dealerTotal === settlement.dealerTotal
    ) {
      continue;
    }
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

/** The player's bets on this round that they were allowed to make. */
function legalBets(ctx: RoundCtx, deckCount: number): Bet[] {
  const { round, issues } = ctx;
  return ctx.bets.filter((bet) => {
    if (bet.amount < ctx.minBet || bet.amount > ctx.maxBet) {
      issues.push(`round ${round}: bet ${bet.amount} is outside [${ctx.minBet}, ${ctx.maxBet}] (ignored)`);
    } else if (bet.amount > ctx.balanceBefore) {
      issues.push(`round ${round}: bet ${bet.amount} exceeds the player's ${ctx.balanceBefore} chips (ignored)`);
    } else if (bet.cutOffset >= deckCount) {
      issues.push(`round ${round}: cut offset ${bet.cutOffset} is out of range (ignored)`);
    } else {
      return true;
    }
    return false;
  });
}

/**
 * The player signed two versions of one decision. Only losing every chip makes
 * that worthless: a smaller penalty could still beat the losses it wipes out
 * in this round or, by changing the balance, in later ones.
 */
function forfeitAll(view: RoundView, ctx: RoundCtx): RoundView {
  return { ...view, phase: "settled", outcome: "player_forfeit", delta: -ctx.balanceBefore };
}

/** Root rebuild + legal-52-card-deck check. Returns whether it is clean. */
function auditRevealComposition(ctx: RoundCtx, root: string, issues: string[]): boolean {
  return ctx.reveals.every(({ cards, salt }) => {
    if (!revealMatchesRoot(cards, salt, root)) {
      issues.push(`CHEAT: round ${ctx.round} shoe reveal does not match the commitment`);
      return false;
    }
    if (!isLegalDeck(cards)) {
      issues.push(`CHEAT: round ${ctx.round} revealed shoe is not a legal 52-card deck`);
      return false;
    }
    return true;
  });
}

/** Every face-up card dealt must be the one the revealed shoe holds at its index. */
function auditDealtAgainstReveal(
  ctx: RoundCtx,
  faceUp: Map<number, Card>,
  view: RoundView,
  issues: string[],
): void {
  // Every reveal rebuilt the root, so they all hold the same cards.
  const cards = ctx.reveals[0]?.cards;
  if (!cards) return;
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
