/**
 * The browser player's view of the table.
 *
 * A full re-render on every state change — the table is small and there are no
 * text inputs to lose focus on (bets are placed with chips). The visual
 * language follows the "Cyan Royale" mockup; the controls are exactly what the
 * engine supports: one bet, then hit / stand / double, then leave.
 */

import { cardLabel, handValue, type Card } from "../src/deck.js";
import type { RoundView, TableState } from "../src/game-state.js";
import type { TableEngine } from "../src/table-engine.js";

type Conn = { relay: boolean; dealer: boolean };

const PIP: Record<string, string> = { C: "♣", D: "♦", H: "♥", S: "♠" };
const RED = new Set(["D", "H"]);

const OUTCOME_TEXT: Record<string, string> = {
  player_blackjack: "Blackjack!",
  player_win: "You win",
  dealer_bust: "Dealer busts — you win",
  push: "Push",
  dealer_win: "Dealer wins",
  player_bust: "Bust",
};

let staged = 0;
let lastBettingRound = -1;
let recapDismissed = -1;

/**
 * Wire the view to a mount point and return a `rerender` the caller drives from
 * both `client.onChange` and a slow interval (connection dots, flash timeout).
 */
export function mountUI(
  root: HTMLElement,
  engine: TableEngine,
  getConn: () => Conn,
): () => void {
  const rerender = () => render(root, engine, getConn());
  root.addEventListener("click", (ev) => {
    const el = (ev.target as HTMLElement).closest("[data-act]") as HTMLElement | null;
    if (!el) return;
    handleAction(el.dataset.act!, el.dataset.arg, engine);
    rerender();
  });
  rerender();
  return rerender;
}

function handleAction(act: string, arg: string | undefined, engine: TableEngine): void {
  const s = engine.state();
  const cap = Math.min(s.maxBet, s.balance);
  if (act === "chip") staged = clamp(staged + Number(arg), 0, cap);
  else if (act === "clear") staged = 0;
  else if (act === "min") staged = s.minBet;
  else if (act === "max") staged = cap;
  else if (act === "deal") {
    const r = engine.placeBet(staged || s.minBet);
    if (r.ok) staged = 0;
    else flash(r.reason);
  } else if (act === "hit") toast(engine.hit());
  else if (act === "stand") toast(engine.stand());
  else if (act === "double") toast(engine.double());
  else if (act === "leave") engine.leave();
  else if (act === "recap-continue") recapDismissed = Number(arg);
}

function toast(r: { ok: true } | { ok: false; reason: string }): void {
  if (!r.ok) flash(r.reason);
}

let flashMsg = "";
let flashAt = 0;
function flash(msg: string): void {
  flashMsg = msg;
  flashAt = Date.now();
}

function render(root: HTMLElement, engine: TableEngine, conn: Conn): void {
  const s = engine.state();
  if (s.phase === "betting" && s.round !== lastBettingRound) {
    lastBettingRound = s.round;
    staged = 0;
  }

  const a = s.active;
  const showFlash = flashMsg && Date.now() - flashAt < 4000;

  root.innerHTML = `
    <div class="min-h-screen flex flex-col">
      ${header(s, conn)}
      <main class="flex-1 w-full max-w-[1400px] mx-auto px-4 sm:px-6 py-4 grid grid-cols-1 xl:grid-cols-12 gap-5">
        <section class="xl:col-span-9 flex flex-col gap-4">
          ${s.issues.length ? issuesBanner(s.issues) : ""}
          ${felt(s, a)}
          ${actionRail(s, a)}
        </section>
        <aside class="xl:col-span-3 flex flex-col gap-4">
          ${provablyFair(s, a)}
          ${history(s)}
        </aside>
      </main>
    </div>
    ${recap(s)}
    ${showFlash ? `<div class="fixed bottom-6 left-1/2 -translate-x-1/2 z-50 px-4 py-2 rounded-xl bg-error-container text-on-error-container shadow-2xl text-sm font-semibold">${esc(flashMsg)}</div>` : ""}
  `;

  if (showFlash) setTimeout(() => render(root, engine, conn), 4000 - (Date.now() - flashAt));
}

function header(s: TableState, conn: Conn): string {
  const dot = (ok: boolean) =>
    `<span class="w-2 h-2 rounded-full ${ok ? "bg-secondary" : "bg-outline"} ${ok ? "animate-pulse" : ""}"></span>`;
  return `
    <header class="w-full bg-surface-container-low/95 backdrop-blur-xl border-b border-outline-variant/40">
      <div class="max-w-[1400px] mx-auto h-16 px-4 sm:px-6 flex items-center justify-between gap-4">
        <div class="flex items-center gap-3">
          <div class="w-9 h-9 rounded-xl bg-primary-container flex items-center justify-center text-on-primary-container">
            <span class="material-symbols-outlined text-[20px]">playing_cards</span>
          </div>
          <div class="flex flex-col leading-none">
            <span class="font-display text-xl text-primary">Cyan Royale</span>
            <span class="text-[10px] uppercase tracking-[0.2em] text-secondary">Blackjack over Peerkit</span>
          </div>
        </div>
        <div class="hidden md:flex items-center gap-3 text-[11px] uppercase tracking-widest">
          <span class="flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-surface-container-lowest">
            ${dot(conn.relay)} <span class="text-on-surface-variant">Relay</span>
          </span>
          <span class="flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-surface-container-lowest">
            ${dot(conn.dealer)} <span class="text-on-surface-variant">Dealer</span>
          </span>
          <span class="flex items-center gap-1.5 px-3 py-1.5 rounded-full bg-surface-container-lowest text-primary">
            <span class="material-symbols-outlined text-[15px]">verified_user</span> Committed shoe
          </span>
        </div>
        <div class="flex items-center gap-2 px-4 py-1.5 bg-surface-container-lowest rounded-full">
          <span class="text-[10px] uppercase tracking-widest text-primary">Bankroll</span>
          <span class="font-extrabold text-secondary tabular-nums">${s.balance.toLocaleString()}</span>
        </div>
      </div>
    </header>`;
}

function felt(s: TableState, a: RoundView | null): string {
  const dealerCards = a?.dealerCards ?? [];
  const holeDown = !!a && a.bet !== null && a.phase !== "settled" && !a.holeRevealed;
  const dealerScore = a?.holeRevealed
    ? scoreLabel(a.dealerCards)
    : dealerCards[0]
      ? `shows ${scoreLabel([dealerCards[0]])}`
      : "—";

  const playerCards = a?.playerCards ?? [];
  const turn = turnIndicator(s);

  return `
    <div class="relative rounded-[2.5rem] bg-surface-container-lowest/80 border border-outline-variant/40 shadow-[inset_0_0_120px_rgba(0,127,136,0.12),0_20px_50px_rgba(0,0,0,0.7)] overflow-hidden">
      <div class="absolute inset-0 pointer-events-none bg-[radial-gradient(ellipse_80%_60%_at_50%_35%,rgba(0,127,136,0.18)_0%,transparent_70%)]"></div>
      <div class="relative px-6 py-8 flex flex-col items-center gap-6 min-h-[520px]">

        <div class="flex flex-col items-center gap-3">
          <div class="px-3 py-1 rounded-full bg-surface-container-high flex items-center gap-2">
            <span class="w-1.5 h-1.5 rounded-full bg-primary animate-pulse"></span>
            <span class="text-[10px] uppercase tracking-[0.2em] text-outline">Dealer</span>
            <span class="text-xs font-bold text-primary tabular-nums">${dealerScore}</span>
          </div>
          <div class="flex items-end">${
            dealerCards.length
              ? dealerCards.map((c, i) => cardEl(c, holeDown && i === 1, i)).join("")
              : cardPlaceholder(0) + cardPlaceholder(1)
          }</div>
        </div>

        <div class="text-center flex flex-col items-center gap-1 py-2">
          <div class="font-display text-lg sm:text-2xl uppercase tracking-[0.22em] text-primary/80">Blackjack pays 3 to 2</div>
          <div class="text-[11px] uppercase tracking-widest text-on-surface-variant/70">
            Dealer stands on all 17 · Single deck, re-committed each round
          </div>
          <div class="mt-3">${turn}</div>
        </div>

        <div class="flex flex-col items-center gap-3">
          <div class="flex items-end">${
            playerCards.length
              ? playerCards.map((c, i) => cardEl(c, false, i)).join("")
              : cardPlaceholder(0) + cardPlaceholder(1)
          }</div>
          <div class="px-4 py-1.5 rounded-full bg-surface-container-high flex items-center gap-2 shadow-lg">
            <span class="text-[10px] uppercase tracking-[0.2em] text-on-surface">You</span>
            <span class="px-2 py-0.5 rounded bg-secondary-container/20 text-secondary font-extrabold tabular-nums">${
              playerCards.length ? scoreLabel(playerCards) : "—"
            }</span>
            ${a && a.bet !== null ? betChip(a) : ""}
          </div>
        </div>

      </div>
    </div>`;
}

function betChip(a: RoundView): string {
  return `<span class="ml-1 flex items-center gap-1 text-[11px] uppercase tracking-widest text-primary">
    <span class="material-symbols-outlined text-[15px]">poker_chip</span>
    ${a.amountAtRisk}${a.doubled ? " (doubled)" : ""}
  </span>`;
}

function turnIndicator(s: TableState): string {
  const pill = (icon: string, text: string, glow = false) =>
    `<span class="px-4 py-1.5 rounded-full bg-surface-container-high flex items-center gap-2 ${
      glow ? "shadow-[0_0_20px_rgba(0,210,193,0.35)]" : ""
    }">
      <span class="material-symbols-outlined text-secondary text-[16px]">${icon}</span>
      <span class="text-xs font-bold uppercase tracking-wider text-secondary">${text}</span>
    </span>`;
  switch (s.phase) {
    case "waiting_for_open":
      return pill("hourglass_top", "Waiting for the dealer");
    case "betting":
      return pill("payments", "Place your bet", true);
    case "dealing":
      return pill("style", "Dealing");
    case "player_turn":
      return s.active?.needsPlayerDecision
        ? pill("touch_app", "Your action", true)
        : pill("style", "Drawing your card");
    case "dealer_turn":
      return pill("robot_2", "Dealer plays");
    case "awaiting_result":
      return pill("calculate", "Settling");
    case "round_over":
      return pill("done_all", "Round over");
    case "closed":
      return pill("lock", "Table closed");
  }
}

function actionRail(s: TableState, a: RoundView | null): string {
  const betting = s.phase === "betting";
  const canDecide = s.phase === "player_turn" && !!a?.needsPlayerDecision;
  const canDouble = canDecide && (a?.playerCards.length ?? 0) === 2 && (a?.bet ?? 0) * 2 <= s.balance;
  const cap = Math.min(s.maxBet, s.balance);
  const chips = [s.minBet, 25, 50, 100, 250, 500, 1000, 2500, 5000]
    .filter((c, i, arr) => c >= 1 && c <= cap && arr.indexOf(c) === i)
    .sort((x, y) => x - y);

  const btn = (act: string, label: string, icon: string, kind: "primary" | "ghost" | "hero", on: boolean) => {
    const base = "px-5 py-2.5 rounded-xl text-sm font-bold uppercase tracking-wider flex items-center gap-2 transition-all";
    const style = !on
      ? "bg-surface-container-lowest/60 text-outline/40 cursor-not-allowed"
      : kind === "hero"
        ? "bg-secondary text-on-secondary shadow-[0_0_24px_rgba(0,210,193,0.5)] hover:scale-105 active:scale-95"
        : kind === "primary"
          ? "bg-surface-container-high text-on-surface hover:bg-surface-bright"
          : "bg-surface-container text-primary hover:text-secondary hover:bg-surface-container-high";
    return `<button data-act="${act}" ${on ? "" : "disabled"} class="${base} ${style}">
      <span class="material-symbols-outlined text-[18px]">${icon}</span>${label}
    </button>`;
  };

  return `
    <div class="w-full bg-surface-container-low/95 backdrop-blur-xl rounded-2xl border border-outline-variant/40 shadow-[0_-8px_30px_rgba(0,0,0,0.6)] p-4 flex flex-col gap-4">
      <div class="flex flex-wrap items-center justify-between gap-4">
        <div class="flex items-center gap-6">
          <div class="flex flex-col">
            <span class="text-[10px] uppercase tracking-widest text-outline">Balance</span>
            <span class="text-xl font-extrabold tabular-nums">${s.balance.toLocaleString()}</span>
          </div>
          <div class="w-px h-8 bg-surface-container-highest"></div>
          <div class="flex flex-col">
            <span class="text-[10px] uppercase tracking-widest text-secondary">${betting ? "Staged" : "In play"}</span>
            <span class="text-xl font-extrabold text-secondary tabular-nums">${
              betting ? (staged || 0) : a?.amountAtRisk ?? 0
            }</span>
          </div>
          <div class="flex flex-col">
            <span class="text-[10px] uppercase tracking-widest text-outline">Limits</span>
            <span class="text-sm font-semibold text-on-surface-variant tabular-nums">${s.minBet}–${s.maxBet}</span>
          </div>
        </div>

        <div class="flex items-center gap-2 flex-wrap justify-end">
          ${btn("double", "Double", "keyboard_double_arrow_up", "ghost", canDouble)}
          ${btn("stand", "Stand", "front_hand", "primary", canDecide)}
          ${btn("hit", "Hit", "add_circle", "hero", canDecide)}
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-2 ${betting ? "" : "opacity-40 pointer-events-none"}">
        <button data-act="clear" class="w-9 h-9 rounded-full bg-surface-container flex items-center justify-center text-outline hover:text-error" title="Clear bet">
          <span class="material-symbols-outlined text-[18px]">close</span>
        </button>
        <button data-act="min" class="px-3 h-9 rounded-full bg-surface-container text-xs font-bold text-primary uppercase tracking-wider">Min</button>
        ${chips
          .map(
            (c) =>
              `<button data-act="chip" data-arg="${c}" class="min-w-[3rem] h-11 px-3 rounded-full bg-surface-container-high border border-primary/30 text-primary font-bold tabular-nums hover:-translate-y-1 transition-transform">${chipText(c)}</button>`,
          )
          .join("")}
        <button data-act="max" class="px-3 h-9 rounded-full bg-surface-container text-xs font-bold text-primary uppercase tracking-wider">Max</button>
        <button data-act="deal" class="ml-2 px-6 h-11 rounded-xl bg-secondary text-on-secondary font-bold uppercase tracking-wider shadow-[0_0_20px_rgba(0,210,193,0.45)] hover:scale-105 active:scale-95 transition-transform">
          Deal
        </button>
        <button data-act="leave" class="ml-auto px-4 h-9 rounded-full bg-surface-container text-xs font-bold uppercase tracking-wider text-on-surface-variant hover:text-error">
          Leave table
        </button>
      </div>
    </div>`;
}

function provablyFair(s: TableState, a: RoundView | null): string {
  const rounds = s.rounds.filter((r) => r.phase === "settled");
  const revealed = rounds.filter((r) => r.shoeRevealed);
  const dirty = rounds.filter((r) => r.shoeRevealed && !r.auditClean).length;
  const status = dirty
    ? { txt: `${dirty} shoe audit${dirty > 1 ? "s" : ""} FAILED`, cls: "text-error", icon: "gpp_bad" }
    : revealed.length
      ? { txt: `${revealed.length} shoe${revealed.length > 1 ? "s" : ""} revealed · all clean`, cls: "text-secondary", icon: "verified_user" }
      : { txt: "No shoe revealed yet", cls: "text-on-surface-variant", icon: "hourglass_top" };

  const live = a && a.merkleRoot && a.phase !== "settled";
  return `
    <div class="bg-surface-container-low rounded-xl border border-outline-variant/40 p-4 flex flex-col gap-3">
      <span class="text-[10px] uppercase tracking-[0.2em] text-outline font-bold">Provably fair</span>
      <div class="flex items-center gap-2 ${status.cls}">
        <span class="material-symbols-outlined text-[18px]">${status.icon}</span>
        <span class="text-sm font-semibold">${status.txt}</span>
      </div>
      ${
        live
          ? `<div class="text-[11px] text-on-surface-variant break-all">
               <div class="uppercase tracking-widest text-outline mb-1">Round ${a!.round} shoe root</div>
               <code class="text-primary">${a!.merkleRoot!.slice(0, 32)}…</code>
             </div>`
          : ""
      }
      <p class="text-[11px] leading-relaxed text-on-surface-variant/80">
        The dealer seals all 52 cards before your bet. Every card is dealt with a
        Merkle proof checked here on arrival; the full shoe is revealed and
        audited when the round ends.
      </p>
    </div>`;
}

function history(s: TableState): string {
  const rows = s.rounds
    .filter((r) => r.phase === "settled")
    .slice(-8)
    .reverse()
    .map((r) => {
      const win = (r.delta ?? 0) > 0;
      const push = (r.delta ?? 0) === 0;
      const dot = win ? "bg-secondary" : push ? "bg-outline" : "bg-error";
      const amt = win ? `+${r.delta}` : push ? "push" : `${r.delta}`;
      const amtCls = win ? "text-secondary" : push ? "text-outline" : "text-error";
      return `<div class="flex items-center justify-between px-3 py-2 bg-surface-container rounded-lg text-xs">
        <span class="flex items-center gap-2">
          <span class="w-2 h-2 rounded-full ${dot}"></span>
          <span class="text-on-surface">R${r.round} · ${esc(OUTCOME_TEXT[r.outcome ?? ""] ?? r.outcome ?? "")}</span>
        </span>
        <span class="font-bold tabular-nums ${amtCls}">${amt}</span>
      </div>`;
    })
    .join("");
  return `
    <div class="bg-surface-container-low rounded-xl border border-outline-variant/40 p-4 flex flex-col gap-2">
      <span class="text-[10px] uppercase tracking-[0.2em] text-outline font-bold">Recent rounds</span>
      ${rows || `<span class="text-xs text-on-surface-variant/70 py-2">No rounds played yet.</span>`}
    </div>`;
}

function issuesBanner(issues: string[]): string {
  return `
    <div class="rounded-xl bg-error-container/90 text-on-error-container border border-error/40 p-3 flex flex-col gap-1">
      <span class="text-[11px] uppercase tracking-widest font-bold flex items-center gap-1.5">
        <span class="material-symbols-outlined text-[16px]">gpp_bad</span> Protocol issues
      </span>
      ${issues.map((i) => `<span class="text-xs">${esc(i)}</span>`).join("")}
    </div>`;
}

function recap(s: TableState): string {
  const last = [...s.rounds].reverse().find((r) => r.phase === "settled");
  if (!last || last.round === recapDismissed) return "";
  if (s.closed) return "";
  const win = (last.delta ?? 0) > 0;
  const push = (last.delta ?? 0) === 0;
  return `
    <div class="fixed inset-0 z-40 flex items-center justify-center bg-surface/70 backdrop-blur-sm">
      <div class="w-[min(92vw,420px)] rounded-2xl bg-surface-container-high border border-outline-variant/50 shadow-2xl p-6 flex flex-col items-center gap-4">
        <span class="font-display text-2xl ${win ? "text-secondary" : push ? "text-on-surface" : "text-error"}">
          ${esc(OUTCOME_TEXT[last.outcome ?? ""] ?? last.outcome ?? "")}
        </span>
        <div class="grid grid-cols-2 gap-3 w-full text-center text-xs">
          <div class="bg-surface-container rounded-lg p-3">
            <div class="uppercase tracking-widest text-outline mb-1">Dealer</div>
            <div class="font-bold">${last.dealerCards.map(cardLabel).join(" ")}</div>
            <div class="text-on-surface-variant">${scoreLabel(last.dealerCards)}</div>
          </div>
          <div class="bg-surface-container rounded-lg p-3">
            <div class="uppercase tracking-widest text-outline mb-1">You</div>
            <div class="font-bold">${last.playerCards.map(cardLabel).join(" ")}</div>
            <div class="text-on-surface-variant">${scoreLabel(last.playerCards)}</div>
          </div>
        </div>
        <div class="text-sm font-bold tabular-nums ${win ? "text-secondary" : push ? "text-on-surface" : "text-error"}">
          ${(last.delta ?? 0) >= 0 ? "+" : ""}${last.delta ?? 0} chips
        </div>
        <div class="text-[11px] uppercase tracking-widest ${
          last.shoeRevealed ? (last.auditClean ? "text-secondary" : "text-error") : "text-outline"
        }">
          Shoe audit: ${last.shoeRevealed ? (last.auditClean ? "clean" : "FAILED") : "pending"}
        </div>
        <button data-act="recap-continue" data-arg="${last.round}" class="mt-1 px-6 py-2 rounded-xl bg-secondary text-on-secondary font-bold uppercase tracking-wider text-sm hover:scale-105 transition-transform">
          Continue
        </button>
      </div>
    </div>`;
}

/* ---------- card + score rendering ---------- */

function cardEl(card: Card, faceDown: boolean, i: number): string {
  const wrap = `relative w-20 h-28 sm:w-24 sm:h-36 rounded-xl shadow-[0_12px_28px_rgba(0,0,0,0.6)] ${
    i === 0 ? "" : "-ml-6 sm:-ml-8"
  } ${i % 2 ? "rotate-2" : "-rotate-2"}`;
  if (faceDown) {
    return `<div class="${wrap} bg-surface-container-low p-1">
      <div class="w-full h-full rounded-lg bg-gradient-to-br from-primary-container via-surface-container-high to-surface-container-lowest flex items-center justify-center">
        <span class="material-symbols-outlined text-secondary text-[26px]">shield</span>
      </div>
    </div>`;
  }
  const red = RED.has(card.suit);
  const col = red ? "text-[#dc2626]" : "text-[#0f172a]";
  const idx = `<div class="flex flex-col items-center leading-none"><span class="font-extrabold text-base sm:text-lg">${card.rank}</span><span class="text-xs sm:text-sm">${PIP[card.suit]}</span></div>`;
  return `<div class="${wrap} bg-[#f4f6f8] ${col} p-2 flex flex-col justify-between">
    ${idx}
    <div class="self-center text-2xl sm:text-4xl">${PIP[card.suit]}</div>
    <div class="rotate-180">${idx}</div>
  </div>`;
}

function cardPlaceholder(i: number): string {
  return `<div class="w-20 h-28 sm:w-24 sm:h-36 rounded-xl border-2 border-dashed border-outline-variant/30 ${
    i === 0 ? "" : "-ml-6 sm:-ml-8"
  }"></div>`;
}

function scoreLabel(cards: Card[]): string {
  if (!cards.length) return "—";
  const v = handValue(cards);
  if (v.bust) return `${v.total} bust`;
  if (v.soft && v.total <= 21) return `${v.total - 10}/${v.total}`;
  return `${v.total}`;
}

function chipText(c: number): string {
  return c >= 1000 ? `${c / 1000}K` : `${c}`;
}

/* ---------- helpers ---------- */

function clamp(n: number, lo: number, hi: number): number {
  return Math.max(lo, Math.min(hi, n));
}

function esc(s: string): string {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}
