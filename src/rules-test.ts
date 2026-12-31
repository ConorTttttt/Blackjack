/**
 * Rules, commitment, and replay checks that need no network.
 *
 *   npm run test:rules
 */

import assert from "node:assert/strict";
import { generateKeyPairSync, sign as edSign } from "node:crypto";
import { isShoeCommit, type GameBlob, type Unsigned } from "./blob-types.js";
import { esc } from "../web/esc.js";
import { networkKeyFor, nodeAccessHandler } from "./access.js";
import { BlobGate, MAX_BLOBS_PER_ROUND } from "./blob-gate.js";
import { ObservableBlobStore } from "./observable-blob-store.js";
import { canonicalJson, randomInt, randomSalt, signingBytes, verifyBlobSignature } from "./crypto.js";
import type { Card } from "./deck.js";
import {
  canonicalDeck,
  cardAt,
  dealerMustHit,
  handValue,
  isBlackjack,
  isLegalDeck,
  sameCard,
  settleRound,
  shuffledDeck,
} from "./deck.js";
import {
  buildShoeTree,
  cardProof,
  canonicalIndexOf,
  revealMatchesRoot,
  shoeRoot,
  verifyCardProof,
} from "./deck-commit.js";
import { buildTableState } from "./game-state.js";
import type {
  Bet,
  Deal,
  GameOpen,
  Leave,
  PlayerAction,
  RoundResult,
  ShoeCommit,
  ShoeReveal,
} from "./blob-types.js";

let failures = 0;
function check(label: string, ok: boolean): void {
  console.log(`${ok ? "  ok  " : "  FAIL"}  ${label}`);
  if (!ok) failures++;
}

function makeAgent() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const spki = publicKey.export({ format: "der", type: "spki" });
  const agentId = Buffer.from(spki.subarray(spki.length - 32)).toString("hex");
  return {
    agentId,
    sign<T extends GameBlob>(unsigned: Unsigned<T>): T {
      const signature = edSign(
        null,
        Buffer.from(signingBytes(unsigned as Unsigned<GameBlob>)),
        privateKey,
      ).toString("hex");
      return { ...unsigned, signature } as T;
    },
  };
}

const GAME = "rules-test";
const c = (rank: Card["rank"], suit: Card["suit"]): Card => ({ rank, suit });

/** A legal 52-card permutation with the given cards forced to the front. */
function shoeWith(top: Card[]): Card[] {
  const rest = canonicalDeck().filter((x) => !top.some((t) => sameCard(t, x)));
  return [...top, ...rest];
}

// ------------------------------------------------------------------ deck rules

function deckRules(): void {
  check("canonical deck is 52 legal cards", isLegalDeck(canonicalDeck()));
  check("hard 20", handValue([c("K", "C"), c("Q", "D")]).total === 20);
  check("soft 17", (() => {
    const v = handValue([c("A", "C"), c("6", "D")]);
    return v.total === 17 && v.soft;
  })());
  check("ace demotes to keep under 21", (() => {
    const v = handValue([c("A", "C"), c("6", "D"), c("10", "H")]);
    return v.total === 17 && !v.soft;
  })());
  check("two aces plus nine is soft 21", handValue([c("A", "C"), c("A", "D"), c("9", "H")]).total === 21);
  check("bust", handValue([c("10", "C"), c("10", "D"), c("5", "H")]).bust);
  check("A+K is a blackjack", isBlackjack([c("A", "C"), c("K", "D")]));
  check("21 on three cards is not a blackjack", !isBlackjack([c("A", "C"), c("5", "D"), c("5", "H")]));
  check("dealer hits 16", dealerMustHit([c("10", "C"), c("6", "D")]));
  check("dealer stands on hard 17", !dealerMustHit([c("10", "C"), c("7", "D")]));
  check("dealer stands on soft 17", !dealerMustHit([c("A", "C"), c("6", "D")]));

  const bet = 10;
  check("blackjack pays 3:2", settleRound([c("A", "C"), c("K", "D")], [c("9", "C"), c("7", "D")], bet).delta === 15);
  check("both naturals push", settleRound([c("A", "C"), c("K", "D")], [c("A", "S"), c("Q", "H")], bet).delta === 0);
  check("higher total wins even money", settleRound([c("K", "C"), c("Q", "D")], [c("10", "C"), c("7", "D")], bet).delta === 10);
  check("lower total loses", settleRound([c("10", "C"), c("7", "D")], [c("K", "C"), c("Q", "D")], bet).delta === -10);
  check("equal totals push", settleRound([c("10", "C"), c("9", "D")], [c("J", "C"), c("9", "H")], bet).delta === 0);
  check("player bust loses even if dealer would bust", settleRound([c("10", "C"), c("6", "D"), c("9", "H")], [c("10", "S"), c("6", "H"), c("9", "C")], bet).delta === -10);
  check("dealer bust pays", settleRound([c("10", "C"), c("8", "D")], [c("10", "S"), c("6", "H"), c("9", "C")], bet).delta === 10);
  check("a doubled loss costs twice", settleRound([c("10", "C"), c("7", "D")], [c("K", "C"), c("Q", "D")], bet * 2).delta === -20);
}

// ------------------------------------------------------------ shoe commitment

function commitment(): void {
  const shoe = shoeWith([c("10", "C"), c("9", "D"), c("K", "C"), c("8", "D")]);
  const salt = randomSalt();
  const tree = buildShoeTree(shoe, salt);

  check("root is deterministic", shoeRoot(shoe, salt) === tree.root);
  check("a different salt gives a different root", shoeRoot(shoe, randomSalt()) !== tree.root);

  let allProofsVerify = true;
  for (const i of [0, 1, 2, 3, 17, 51]) {
    const p = cardProof(tree, i);
    if (!verifyCardProof(tree.root, i, shoe[i]!, p)) allProofsVerify = false;
  }
  check("every card proof verifies against the root", allProofsVerify);

  const p0 = cardProof(tree, 0);
  check("a proof for the wrong card fails", !verifyCardProof(tree.root, 0, c("A", "S"), p0));
  check("a proof presented at the wrong index fails", !verifyCardProof(tree.root, 1, shoe[0]!, p0));
  check("a mangled path fails", !verifyCardProof(tree.root, 0, shoe[0]!, { ...p0, path: [...p0.path.slice(1), "00".repeat(32)] }));
  check("a bad salt fails", !verifyCardProof(tree.root, 0, shoe[0]!, { ...p0, cardSalt: "00".repeat(16) }));

  check("reveal matches its own root", revealMatchesRoot(shoe, salt, tree.root));
  check("reveal with the wrong salt does not", !revealMatchesRoot(shoe, randomSalt(), tree.root));
  check("canonicalIndexOf round-trips", canonicalIndexOf(cardAt(37)) === 37);
}

// ----------------------------------------------------------------- table replay

type Table = {
  dealer: ReturnType<typeof makeAgent>;
  player: ReturnType<typeof makeAgent>;
  open: GameOpen;
  /** The card that lands at a given deal seq, given a round's shoe and cut. */
  at(r: RoundScript, seq: number): Card;
};

function openTable(startingChips = 500, minBet = 10, maxBet = 100): Table {
  const dealer = makeAgent();
  const player = makeAgent();
  const open = dealer.sign<GameOpen>({
    type: "game_open",
    gameId: GAME,
    agentId: dealer.agentId,
    dealerId: dealer.agentId,
    playerId: player.agentId,
    startingChips,
    minBet,
    maxBet,
    timestamp: 1,
  });
  return {
    dealer,
    player,
    open,
    at: (r, seq) => r.shoe[(seq + (r.cutOffset ?? 0)) % 52]!,
  };
}

type RoundScript = {
  round: number;
  shoe: Card[];
  salt: string;
  bet: number;
  cutOffset?: number;
  actions?: PlayerAction["action"][];
  /** Override the settlement the dealer reports (to test the cheat path). */
  fakeResult?: Partial<RoundResult>;
  omitReveal?: boolean;
};

/**
 * Produce a full, honest set of blobs for one round, dealing exactly what the
 * protocol demands from the given shoe.
 */
function honestRound(t: Table, r: RoundScript): GameBlob[] {
  const cut = r.cutOffset ?? 0;
  const tree = buildShoeTree(r.shoe, r.salt);
  const blobs: GameBlob[] = [];
  let ts = 100 + r.round * 1000;
  const next = () => ts++;

  blobs.push(
    t.dealer.sign<ShoeCommit>({
      type: "shoe_commit",
      gameId: GAME,
      agentId: t.dealer.agentId,
      round: r.round,
      merkleRoot: tree.root,
      deckCount: 52,
      timestamp: next(),
    }),
  );
  blobs.push(
    t.player.sign<Bet>({
      type: "bet",
      gameId: GAME,
      agentId: t.player.agentId,
      round: r.round,
      amount: r.bet,
      cutOffset: cut,
      timestamp: next(),
    }),
  );

  const dealFaceUp = (seq: number) => {
    const dealIndex = (seq + cut) % 52;
    blobs.push(
      t.dealer.sign<Deal>({
        type: "deal",
        gameId: GAME,
        agentId: t.dealer.agentId,
        round: r.round,
        seq,
        dealIndex,
        card: tree.cards[dealIndex]!,
        proof: cardProof(tree, dealIndex),
        timestamp: next(),
      }),
    );
  };
  const dealFaceDown = (seq: number) => {
    blobs.push(
      t.dealer.sign<Deal>({
        type: "deal",
        gameId: GAME,
        agentId: t.dealer.agentId,
        round: r.round,
        seq,
        dealIndex: (seq + cut) % 52,
        timestamp: next(),
      }),
    );
  };

  // Opening: player, dealer up, player, dealer hole (face down).
  dealFaceUp(0);
  dealFaceUp(1);
  dealFaceUp(2);
  dealFaceDown(3);

  const playerCards: Card[] = [t.at(r, 0), t.at(r, 2)];
  let nextSeq = 4;
  const actions = r.actions ?? [];
  let step = 0;
  let playerDone = isBlackjack(playerCards);
  for (const action of actions) {
    if (playerDone) break;
    blobs.push(
      t.player.sign<PlayerAction>({
        type: "player_action",
        gameId: GAME,
        agentId: t.player.agentId,
        round: r.round,
        step: step++,
        action,
        timestamp: next(),
      }),
    );
    if (action === "stand") {
      playerDone = true;
      break;
    }
    dealFaceUp(nextSeq);
    playerCards.push(t.at(r, nextSeq));
    nextSeq++;
    if (action === "double") {
      playerDone = true;
      break;
    }
    if (handValue(playerCards).bust) {
      playerDone = true;
      break;
    }
  }

  // Dealer turn: reveal hole, then draw to 17 unless the player is already done.
  dealFaceUp(3);
  const dealerCards: Card[] = [t.at(r, 1), t.at(r, 3)];
  const playerBust = handValue(playerCards).bust;
  const playerNatural = isBlackjack(playerCards);
  if (!playerBust && !playerNatural) {
    while (dealerMustHit(dealerCards)) {
      dealFaceUp(nextSeq);
      dealerCards.push(t.at(r, nextSeq));
      nextSeq++;
    }
  }

  const doubled = actions.includes("double");
  const settle = settleRound(playerCards, dealerCards, r.bet * (doubled ? 2 : 1));
  blobs.push(
    t.dealer.sign<RoundResult>({
      type: "round_result",
      gameId: GAME,
      agentId: t.dealer.agentId,
      round: r.round,
      outcome: r.fakeResult?.outcome ?? settle.outcome,
      playerTotal: r.fakeResult?.playerTotal ?? settle.playerTotal,
      dealerTotal: r.fakeResult?.dealerTotal ?? settle.dealerTotal,
      delta: r.fakeResult?.delta ?? settle.delta,
      timestamp: next(),
    }),
  );

  if (!r.omitReveal) {
    blobs.push(
      t.dealer.sign<ShoeReveal>({
        type: "shoe_reveal",
        gameId: GAME,
        agentId: t.dealer.agentId,
        round: r.round,
        cards: r.shoe,
        salt: r.salt,
        timestamp: next(),
      }),
    );
  }

  return blobs;
}

function tableReplay(): void {
  // --- an honest round the player wins ---------------------------------
  const t = openTable();
  const salt = randomSalt();
  // player 10+K = 20; dealer 9 up + 8 hole = 17, stands.
  const shoe = shoeWith([c("10", "C"), c("9", "D"), c("K", "C"), c("8", "D")]);
  const round0 = honestRound(t, { round: 0, shoe, salt, bet: 20, actions: ["stand"] });
  const s0 = buildTableState(GAME, t.player.agentId, [t.open, ...round0]);
  check("honest round: no issues", s0.issues.length === 0);
  check("honest round: settled", s0.active?.phase === "settled");
  check("honest round: player wins", s0.active?.outcome === "player_win");
  check("honest round: balance credited", s0.balance === 520);
  check("honest round: shoe audit clean", s0.active?.auditClean === true);
  check(
    "both seats derive the same balance and outcome",
    buildTableState(GAME, t.dealer.agentId, [t.open, ...round0]).balance === 520,
  );

  // --- replay is order-independent -----------------------------------
  const shuffled = [t.open, ...round0].sort(() => Math.random() - 0.5);
  check("shuffled delivery reaches the same state", buildTableState(GAME, t.player.agentId, shuffled).active?.outcome === "player_win");

  // --- a tampered card on a deal (re-signed, i.e. a modified dealer) ------
  {
    const tampered = round0.map((b) => {
      if (b.type === "deal" && b.seq === 0 && b.card) {
        // Claim an ace, but keep the proof for the real card, and re-sign so
        // this is not just a signature failure.
        return t.dealer.sign<Deal>({
          type: "deal",
          gameId: GAME,
          agentId: t.dealer.agentId,
          round: b.round,
          seq: b.seq,
          dealIndex: b.dealIndex,
          card: c("A", "S"),
          proof: (b as Deal).proof!,
          timestamp: b.timestamp,
        });
      }
      return b;
    });
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...tampered]);
    check(
      "a deal whose card does not match its proof is caught during play",
      s.issues.some((i) => i.includes("not backed by the shoe commitment")),
    );
    check("...and that round does not settle", s.active?.phase !== "settled");
  }

  // --- a card dealt from the wrong sealed position (re-signed) ----------
  {
    const wrongIndex = round0.map((b) =>
      b.type === "deal" && b.seq === 2 && b.card
        ? t.dealer.sign<Deal>({
            type: "deal",
            gameId: GAME,
            agentId: t.dealer.agentId,
            round: b.round,
            seq: b.seq,
            dealIndex: (b.dealIndex + 5) % 52,
            card: (b as Deal).card!,
            proof: (b as Deal).proof!,
            timestamp: b.timestamp,
          })
        : b,
    );
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...wrongIndex]);
    check(
      "a card dealt from the wrong sealed index is caught",
      s.issues.some((i) => i.includes("came from sealed index")),
    );
  }

  // --- the dealer lies about the result -----------------------------
  {
    const lieRound = honestRound(t, {
      round: 0,
      shoe,
      salt,
      bet: 20,
      actions: ["stand"],
      fakeResult: { outcome: "dealer_win", delta: -20 },
    });
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...lieRound]);
    check(
      "a dishonest round_result is caught by replay",
      s.issues.some((i) => i.includes("replay says")),
    );
    check("...and the honest settlement is what's applied", s.balance === 520);
  }

  // --- the dealer draws when it must stand --------------------------
  {
    // dealer 10 up + 8 hole = 18; an extra dealer draw is illegal.
    const standShoe = shoeWith([c("9", "C"), c("10", "D"), c("9", "S"), c("8", "H"), c("5", "C")]);
    const standSalt = randomSalt();
    const base = honestRound(t, { round: 0, shoe: standShoe, salt: standSalt, bet: 20, actions: ["stand"] });
    const tree = buildShoeTree(standShoe, standSalt);
    const extra = t.dealer.sign<Deal>({
      type: "deal",
      gameId: GAME,
      agentId: t.dealer.agentId,
      round: 0,
      seq: 4,
      dealIndex: 4,
      card: tree.cards[4]!,
      proof: cardProof(tree, 4),
      timestamp: 9_999,
    });
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...base, extra]);
    check(
      "a dealer that draws on a standing hand is caught",
      s.issues.some((i) => i.includes("must stand on")),
    );
  }

  // --- an over-max bet ---------------------------------------------
  {
    const s = buildTableState(GAME, t.player.agentId, [
      t.open,
      ...honestRound(t, { round: 0, shoe, salt, bet: 250, actions: ["stand"] }),
    ]);
    check("a bet above the table maximum is refused", s.issues.some((i) => i.includes("outside")));
  }

  // --- reveal audit: wrong salt ----------------------------------
  {
    const badReveal = round0.map((b) =>
      b.type === "shoe_reveal" ? ({ ...b, salt: randomSalt(), signature: b.signature } as ShoeReveal) : b,
    );
    // re-sign the mutated reveal so it isn't just a signature failure
    const fixed = badReveal.map((b) =>
      b.type === "shoe_reveal"
        ? t.dealer.sign<ShoeReveal>({
            type: "shoe_reveal",
            gameId: GAME,
            agentId: t.dealer.agentId,
            round: b.round,
            cards: (b as ShoeReveal).cards,
            salt: (b as ShoeReveal).salt,
            timestamp: b.timestamp,
          })
        : b,
    );
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...fixed]);
    check(
      "a shoe reveal that does not rebuild the root is caught",
      s.issues.some((i) => i.includes("does not match the commitment")),
    );
  }

  // --- reveal audit: illegal deck composition ------------------
  {
    // A 52-card shoe with a duplicate. Commit ITS root so the root check passes
    // and the deck-legality check is what fires.
    const illegal = shoeWith([c("A", "C")]);
    illegal[51] = c("A", "C"); // now two aces of clubs, missing K of spades
    const badSalt = randomSalt();
    const badTree = buildShoeTree(illegal, badSalt);
    const t2 = openTable();
    const blobs: GameBlob[] = [
      t2.open,
      t2.dealer.sign<ShoeCommit>({
        type: "shoe_commit",
        gameId: GAME,
        agentId: t2.dealer.agentId,
        round: 0,
        merkleRoot: badTree.root,
        deckCount: 52,
        timestamp: 10,
      }),
      t2.player.sign<Bet>({
        type: "bet",
        gameId: GAME,
        agentId: t2.player.agentId,
        round: 0,
        amount: 10,
        cutOffset: 0,
        timestamp: 11,
      }),
      t2.dealer.sign<ShoeReveal>({
        type: "shoe_reveal",
        gameId: GAME,
        agentId: t2.dealer.agentId,
        round: 0,
        cards: illegal,
        salt: badSalt,
        timestamp: 12,
      }),
    ];
    const s = buildTableState(GAME, t2.player.agentId, blobs);
    check(
      "a revealed shoe that is not a legal 52-card deck is caught",
      s.issues.some((i) => i.includes("not a legal 52-card deck")),
    );
  }

  // --- forged blob -------------------------------------------------
  {
    const forged = round0.map((b) =>
      b.type === "round_result" ? ({ ...b, delta: b.delta + 1000 } as RoundResult) : b,
    );
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...forged]);
    check("a tampered blob fails its signature and is dropped", s.issues.some((i) => i.includes("bad signature")));
    check("...leaving the round awaiting a valid result", s.active?.phase === "awaiting_result");
    check("the forged result would not have verified anyway", !verifyBlobSignature(forged.find((b) => b.type === "round_result")!));
  }

  // --- leaving the table ----------------------------------------
  {
    const leave = t.player.sign<Leave>({
      type: "leave",
      gameId: GAME,
      agentId: t.player.agentId,
      afterRound: 0,
      timestamp: 8_000,
    });
    const s = buildTableState(GAME, t.player.agentId, [t.open, ...round0, leave]);
    check("a leave after a settled round closes the table", s.closed && s.phase === "closed");
  }
}

// -------------------------------------------------- one decision, one answer

function contradictions(): void {
  // Player 10+6, dealer 10+7, and the next card (a king) busts the player.
  const bustShoe = shoeWith([c("10", "C"), c("10", "D"), c("6", "C"), c("7", "D"), c("K", "C"), c("5", "C")]);
  const winShoe = shoeWith([c("10", "C"), c("9", "D"), c("K", "C"), c("8", "D")]);
  const t = openTable();
  const view = (blobs: GameBlob[], dealerId: string | null = null) =>
    buildTableState(GAME, t.player.agentId, blobs, dealerId);
  const act = (round: number, step: number, action: PlayerAction["action"], timestamp: number) =>
    t.player.sign<PlayerAction>({
      type: "player_action", gameId: GAME, agentId: t.player.agentId, round, step, action, timestamp,
    });
  const bet = (round: number, amount: number, cutOffset: number, timestamp: number) =>
    t.player.sign<Bet>({
      type: "bet", gameId: GAME, agentId: t.player.agentId, round, amount, cutOffset, timestamp,
    });
  const leave = (who: Table["dealer"], afterRound: number) =>
    who.sign<Leave>({ type: "leave", gameId: GAME, agentId: who.agentId, afterRound, timestamp: 2 });

  const bust = [t.open, ...honestRound(t, { round: 0, shoe: bustShoe, salt: randomSalt(), bet: 20, actions: ["hit"] })];
  const win = [t.open, ...honestRound(t, { round: 0, shoe: winShoe, salt: randomSalt(), bet: 20, actions: ["stand"] })];
  check("a bust costs the bet", view(bust).balance === 480);

  for (const timestamp of [2, 99_999]) {
    const s = view([...bust, act(0, 0, "stand", timestamp)]);
    check(`a second, different move dated ${timestamp} forfeits the player's chips`,
      s.closed && s.balance === 0 && s.active?.outcome === "player_forfeit");
  }
  check("the same move twice is harmless", view([...bust, act(0, 0, "hit", 2)]).balance === 480);
  check("a second, different bet forfeits the player's chips",
    view([...bust, bet(0, 10, 0, 2)]).balance === 0 && view([...bust, bet(0, 20, 7, 2)]).balance === 0);
  check("a bet that was never legal changes nothing", view([...bust, bet(0, 9_999, 0, 2)]).balance === 480);

  // --- doubles
  const three = view([t.open, ...honestRound(t, {
    round: 0,
    shoe: shoeWith([c("2", "C"), c("10", "D"), c("3", "C"), c("7", "D"), c("4", "C"), c("K", "C")]),
    salt: randomSalt(), bet: 20, actions: ["hit", "double"],
  })]);
  check("a double on three cards is ignored",
    three.active?.phase === "player_turn" && three.active.amountAtRisk === 20 && three.active.actionsSeen === 1);
  const poor = openTable(30);
  const broke = buildTableState(GAME, poor.player.agentId, [poor.open, ...honestRound(poor, {
    round: 0, shoe: bustShoe, salt: randomSalt(), bet: 20, actions: ["double"],
  })]);
  check("a double the player cannot cover is ignored",
    broke.active?.phase === "player_turn" && broke.active.amountAtRisk === 20 && !broke.active.doubled);
  const doubled = view([t.open, ...honestRound(t, { round: 0, shoe: bustShoe, salt: randomSalt(), bet: 20, actions: ["double"] })]);
  check("a legal double still doubles the loss", doubled.balance === 460 && doubled.issues.length === 0);

  // --- the opening
  const { signature: _s, ...terms } = t.open;
  const rich = { ...terms, startingChips: 1_000_000, timestamp: 0 };
  const byPlayer = t.player.sign<GameOpen>({ ...rich, agentId: t.player.agentId });
  check("only the dealer it names can open a table",
    view([...bust, byPlayer]).balance === 480 && !view([...bust, byPlayer]).closed);
  const stranger = makeAgent();
  const theirs = stranger.sign<GameOpen>({ ...rich, agentId: stranger.agentId, dealerId: stranger.agentId });
  check("a stranger's opening is ignored once the dealer is known",
    view([...bust, theirs], t.dealer.agentId).balance === 480);
  const reopen = (over: Partial<GameOpen>) => t.dealer.sign<GameOpen>({ ...terms, ...over, timestamp: 0 });
  const profits = [{ minBet: 90 }, { startingChips: 5 }, { startingChips: 9_000 }, { playerId: stranger.agentId }]
    .flatMap((over) => [[...win, reopen(over)], [reopen(over), ...win]])
    .map((blobs) => view(blobs, t.dealer.agentId));
  check("a dealer cannot undo losses by opening again, in either order",
    profits.every((s) => s.balance - s.startingChips === 20 && s.rounds.length === 1));
  check("opening on two sets of terms closes the table and is flagged",
    profits.every((s) => s.closed && s.issues.some((i) => i.includes("CHEAT"))));

  // --- the dealer's own contradiction
  const secondRoot = t.dealer.sign<ShoeCommit>({
    type: "shoe_commit", gameId: GAME, agentId: t.dealer.agentId, round: 0,
    merkleRoot: shoeRoot(bustShoe, randomSalt()), deckCount: 52, timestamp: 2,
  });
  check("a dealer cannot undo a win by sealing a second shoe", view([...win, secondRoot]).balance === 540);

  // --- leaving, rounds, and results
  const second = honestRound(t, { round: 1, shoe: bustShoe, salt: randomSalt(), bet: 50, actions: ["hit"] });
  const both = [...win, ...second];
  check("two rounds add up", view(both).balance === 470);
  check("a leave naming an earlier round does not undo the later one",
    view([...both, leave(t.player, 0)]).balance === 470 && view([...both, leave(t.dealer, 0)]).balance === 470);
  check("a leave naming the last round still closes the table", view([...both, leave(t.player, 1)]).closed);
  const far = t.dealer.sign<ShoeCommit>({
    type: "shoe_commit", gameId: GAME, agentId: t.dealer.agentId, round: Number.MAX_SAFE_INTEGER,
    merkleRoot: "00".repeat(32), deckCount: 52, timestamp: 3,
  });
  check("a commitment past a gap is not replayed", view([...bust, far]).round === 0);
  const lie = t.dealer.sign<RoundResult>({
    type: "round_result", gameId: GAME, agentId: t.dealer.agentId, round: 0,
    outcome: "dealer_win", playerTotal: 1, dealerTotal: 2, delta: -20, timestamp: 99_999,
  });
  check("a false result is reported even when dated after the true one",
    view([...win, lie]).issues.some((i) => i.includes("replay says")));

  // --- a seat that lost its own moves in a restart
  const forgot = view(bust.filter((b) => b.type !== "player_action"));
  check("a player is not asked again for a move the dealer has answered",
    forgot.active?.phase === "player_turn" && !forgot.active.needsPlayerDecision);
}

// --------------------------------------------------- the edges of the network

async function edges(): Promise<void> {
  const key = networkKeyFor(GAME);
  const admit = nodeAccessHandler(key, ["/ip4/127.0.0.1/tcp/1/p2p/12D3Relay"]);
  const none = new Uint8Array(0);
  check("the game key gets a peer in", await admit("12D3Someone", key));
  check("a peer without it is refused",
    !(await admit("12D3Someone", none)) && !(await admit("12D3Someone", networkKeyFor("other"))));
  check("the relay this node chose needs no key", await admit("12D3Relay", none));

  const agent = makeAgent();
  const blob = (n: number, over: Partial<Leave> = {}) => {
    const signed = agent.sign<Leave>({
      type: "leave", gameId: GAME, agentId: agent.agentId, afterRound: 0, timestamp: n,
    });
    return new TextEncoder().encode(canonicalJson({ ...signed, ...over }));
  };
  const store = new ObservableBlobStore(new BlobGate(GAME));
  check("an unsigned change is not stored", store.accept(blob(1, { timestamp: 2 }), agent.agentId, 1) === null);
  check("a blob from another author is not stored", store.accept(blob(1), makeAgent().agentId, 1) === null);
  check("an oversized blob is not stored", store.accept(new Uint8Array(100_000), agent.agentId, 1) === null);
  let stored = 0;
  for (let i = 0; i < MAX_BLOBS_PER_ROUND + 20; i++) {
    if (store.accept(blob(i), agent.agentId, i + 1) !== null) stored++;
  }
  check("one author can store only so much per round", stored === MAX_BLOBS_PER_ROUND);
  check("a stored blob offered again uses no more of that", store.accept(blob(0), agent.agentId, 1) !== null);

  const page = esc(`<img src=x onerror="a('b')">&`);
  const commit = {
    type: "shoe_commit", gameId: GAME, agentId: agent.agentId, round: 0,
    deckCount: 52, timestamp: 1, signature: "",
  };
  check("a shoe root must be 64 hex digits",
    isShoeCommit({ ...commit, merkleRoot: "ab".repeat(32) }) &&
      ["", "ab", "AB".repeat(32), `${"ab".repeat(32)}\n`, "<img src=x>".padEnd(64, "a")]
        .every((merkleRoot) => !isShoeCommit({ ...commit, merkleRoot })));
  check("text placed in a page is inert", !/[<>"']/.test(page) && page.endsWith("&amp;"));

  check("a shuffle is a whole deck", isLegalDeck(shuffledDeck()));
  const seen = new Set(Array.from({ length: 2_000 }, () => randomInt(52)));
  assert(Math.min(...seen) >= 0 && Math.max(...seen) < 52);
  check("random integers cover their range", seen.size === 52);
}

async function main(): Promise<void> {
  console.log("\nblackjack rules test\n");
  deckRules();
  commitment();
  tableReplay();
  contradictions();
  await edges();
  console.log(
    failures === 0 ? "\nall rules checks passed\n" : `\n${failures} rules check(s) failed\n`,
  );
  process.exit(failures === 0 ? 0 : 1);
}

await main();
