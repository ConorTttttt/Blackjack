/**
 * The terminal front-end. The dealer's view is a running log — the dealer seat
 * makes no decisions. The player's view prompts for a bet and then for a move
 * each turn, unless `--auto` is driving a bot.
 */

import { createInterface, type Interface } from "node:readline";
import { cardLabel, handValue } from "../deck.js";
import type { TableState } from "../game-state.js";
import { short } from "../game-state.js";
import type { TableEngine } from "../table-engine.js";

function hand(cards: { rank: string; suit: string }[]): string {
  if (cards.length === 0) return "—";
  const v = handValue(cards as never);
  const label = cards.map((c) => cardLabel(c as never)).join(" ");
  return `${label}  (${v.soft && !v.bust ? `${v.total - 10}/${v.total}` : v.total}${v.bust ? " BUST" : ""})`;
}

function renderPlayer(s: TableState): string {
  const a = s.active;
  const lines: string[] = [];
  lines.push("");
  lines.push(`  chips ${s.balance}    round ${s.round}    (bets ${s.minBet}–${s.maxBet})`);
  if (a && a.bet !== null) {
    lines.push(`  bet ${a.bet}${a.doubled ? " → doubled to " + a.amountAtRisk : ""}`);
    lines.push(`  dealer  ${a.holeRevealed ? hand(a.dealerCards) : `${a.dealerCards[0] ? cardLabel(a.dealerCards[0]) : "?"}  ??`}`);
    lines.push(`  you     ${hand(a.playerCards)}`);
    if (a.phase === "settled") {
      lines.push(`  → ${a.outcome}  ${a.delta! >= 0 ? "+" : ""}${a.delta}`);
    }
  }
  for (const i of s.issues) lines.push(`  ! ${i}`);
  lines.push("");
  return lines.join("\n");
}

function renderDealer(s: TableState): string {
  const a = s.active;
  const lines: string[] = [""];
  lines.push(`  DEALER   player ${short(s.playerId)}   chips ${s.balance}   round ${s.round}   phase ${s.phase}`);
  if (a && a.bet !== null) {
    lines.push(`  bet ${a.amountAtRisk}   player ${hand(a.playerCards)}   dealer ${a.holeRevealed ? hand(a.dealerCards) : "(hole down)"}`);
    if (a.phase === "settled") {
      lines.push(`  → ${a.outcome}  player ${a.delta! >= 0 ? "+" : ""}${a.delta}   audit ${a.shoeRevealed ? (a.auditClean ? "clean" : "FAILED") : "pending"}`);
    }
  }
  for (const i of s.issues) lines.push(`  ! ${i}`);
  return lines.join("\n");
}

export async function runTerminal(
  engine: TableEngine,
  opts: { interactive: boolean },
): Promise<void> {
  const isDealer = engine.role === "dealer";
  const render = isDealer ? renderDealer : renderPlayer;

  let rl: Interface | null = null;
  if (opts.interactive) {
    rl = createInterface({ input: process.stdin, output: process.stdout });
  }

  let lastKey = "";
  let prompting = false;

  const tick = async (): Promise<void> => {
    const s = engine.state();
    const key = JSON.stringify([s.phase, s.balance, s.round, s.active?.playerCards.length, s.active?.dealerCards.length, s.active?.phase, s.issues.length, s.closed]);
    if (key !== lastKey) {
      lastKey = key;
      console.log(render(s));
    }
    if (s.closed) {
      console.log(`\n  table closed — ${s.closedReason}\n`);
      rl?.close();
      process.exit(0);
    }
    if (!opts.interactive || isDealer || prompting || !rl) return;

    if (s.phase === "betting") {
      prompting = true;
      const answer = await ask(rl, `  bet (${s.minBet}-${Math.min(s.maxBet, s.balance)}, or 'leave'): `);
      prompting = false;
      if (answer.trim().toLowerCase() === "leave") return engine.leave();
      const amount = Number(answer.trim());
      const res = engine.placeBet(amount);
      if (!res.ok) console.log(`  ${res.reason}`);
    } else if (s.phase === "player_turn" && s.active?.needsPlayerDecision) {
      prompting = true;
      const canDouble = (s.active?.playerCards.length ?? 0) === 2;
      const answer = await ask(rl, `  [h]it / [s]tand${canDouble ? " / [d]ouble" : ""}: `);
      prompting = false;
      const c = answer.trim().toLowerCase()[0];
      const res = c === "h" ? engine.hit() : c === "d" ? engine.double() : c === "s" ? engine.stand() : { ok: false, reason: "h, s or d" };
      if (!res.ok) console.log(`  ${res.reason}`);
    }
  };

  const loop = setInterval(() => void tick(), 250);
  loop.unref?.();
  await tick();
  // Keep the process alive.
  await new Promise(() => {});
}

function ask(rl: Interface, q: string): Promise<string> {
  return new Promise((resolve) => rl.question(q, resolve));
}
