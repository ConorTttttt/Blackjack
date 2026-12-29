/*
 * The Holochain client wrapper (brief §5.3–5.5).
 *
 *  - one `AppWebsocket`, connected from the launcher/hc-spin environment;
 *  - one signal subscription -> a debounced `refresh()` so a gossip burst
 *    collapses to a single fetch;
 *  - a peer-count poll for the header dot;
 *  - `withRetry` for the cross-agent `IncompleteCommit` / `DepMissingFromDht`
 *    that a validation `must_get` raises before the dependency has gossiped.
 */

import {
  AppWebsocket,
  type AppClient,
  encodeHashToBase64,
} from "@holochain/client";
import type { ActKind, DealerStep, History, RoundView } from "./types";

const ROLE = "table"; // the provisioned base cell — "quick play"
const ZOME = "table";

/**
 * Human-shareable game code: 12 chars (60 bits), no easily-confused glyphs.
 * The code is the only thing keeping strangers off a private table, so it has
 * to be too long to guess.
 */
const CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
function newCode(len = 12): string {
  const bytes = crypto.getRandomValues(new Uint8Array(len));
  return Array.from(bytes, (b) => CODE_ALPHABET[b % CODE_ALPHABET.length]).join("");
}
function normCode(c: string): string {
  return c.trim().toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 12);
}

function isDepMissing(err: unknown): boolean {
  const s = String((err as Error)?.message ?? err);
  return s.includes("IncompleteCommit") || s.includes("DepMissingFromDht");
}

async function withRetry<T>(fn: () => Promise<T>, tries = 6, delayMs = 700): Promise<T> {
  let last: unknown;
  for (let i = 0; i < tries; i++) {
    try {
      return await fn();
    } catch (e) {
      last = e;
      if (!isDepMissing(e)) throw e;
      await new Promise((r) => setTimeout(r, delayMs));
    }
  }
  throw last;
}

export class Table {
  client: AppClient;
  myPubKeyB64 = $state("");

  /** role name zome calls route to — the base cell, or a clone `"table.N"`. */
  cell = $state<string>(ROLE);
  /** network seed of the current game; null = the base "quick play" table. */
  gameCode = $state<string | null>(null);

  round = $state(0);
  view = $state<RoundView | null>(null);
  history = $state<History | null>(null);
  loading = $state(true);
  peers = $state<number | null>(null);
  /** transient "published locally — propagating" note under an action */
  pending = $state<string | null>(null);
  lastError = $state<string | null>(null);

  #debounce: ReturnType<typeof setTimeout> | null = null;
  #historyForRound = -1;

  private constructor(client: AppClient) {
    this.client = client;
  }

  static async connect(): Promise<Table> {
    const client = await AppWebsocket.connect();
    const t = new Table(client);
    try {
      const info = await client.appInfo();
      // 0.20 AppInfo carries the agent key at the top level
      const key = (info as unknown as { agent_pub_key?: Uint8Array })?.agent_pub_key;
      if (key) t.myPubKeyB64 = encodeHashToBase64(key);
    } catch {
      /* non-fatal */
    }

    client.on("signal", () => t.scheduleRefresh());
    t.pollPeers();

    // ?join=<code> -> rejoin that private game on load
    const join = new URLSearchParams(location.search).get("join");
    if (join) {
      try {
        await t.joinGame(join);
      } catch (e) {
        t.lastError = cleanErr(e);
      }
    }

    // The `table` zome emits no signals yet, so poll `get_round` on a timer as
    // well — cheap, and the gossip-driven `scheduleRefresh` still collapses
    // bursts once signals land (phase 2 upgrade note in holochain/README.md).
    t.pollView();
    await t.refresh();
    void t.refreshHistory();
    return t;
  }

  // ---- private games (a per-code clone of the `table` DNA) -----------

  /** Find a clone of `table` already made for `seed`, or make one. */
  private async cloneFor(seed: string): Promise<string> {
    try {
      const info = await this.client.appInfo();
      const cells = (info?.cell_info?.[ROLE] ?? []) as Array<{
        type: string;
        value: { clone_id?: string; name?: string; dna_modifiers?: { network_seed?: string } };
      }>;
      const existing = cells.find(
        (c) =>
          c.type === "cloned" &&
          (c.value?.dna_modifiers?.network_seed === seed || c.value?.name === seed),
      );
      if (existing?.value?.clone_id) return existing.value.clone_id;
    } catch {
      /* fall through to create */
    }
    const clone = await this.client.createCloneCell({
      role_name: ROLE,
      modifiers: { network_seed: seed },
      name: seed,
    });
    return (clone as unknown as { clone_id: string }).clone_id;
  }

  private async switchTo(cell: string, code: string | null) {
    this.cell = cell;
    this.gameCode = code;
    this.round = 0;
    this.view = null;
    this.history = null;
    this.#historyForRound = -1;
    const url = new URL(location.href);
    if (code) url.searchParams.set("join", code);
    else url.searchParams.delete("join");
    history.replaceState(null, "", url);
    await this.refresh();
    void this.refreshHistory();
  }

  /** Create a fresh private game and switch to it. Returns the shareable code. */
  async newGame(): Promise<string> {
    const code = newCode();
    await this.switchTo(await this.cloneFor(code), code);
    return code;
  }

  /** Join an existing private game by its code. */
  async joinGame(codeInput: string) {
    const code = normCode(codeInput);
    if (!code) throw new Error("enter a game code");
    await this.switchTo(await this.cloneFor(code), code);
  }

  /** Back to the base "quick play" table. */
  async leaveGame() {
    await this.switchTo(ROLE, null);
  }

  /** `origin/path?join=CODE` for the current game. */
  shareLink(): string {
    if (!this.gameCode) return location.href;
    const u = new URL(location.href);
    u.searchParams.set("join", this.gameCode);
    return u.toString();
  }

  async refreshHistory() {
    try {
      this.history = await this.call<History>("get_history", null);
    } catch {
      /* leave the last known value */
    }
  }

  private pollView() {
    const tick = async () => {
      await this.refresh();
      setTimeout(tick, 1500);
    };
    setTimeout(tick, 1500);
  }

  private async call<T>(fn_name: string, payload: unknown): Promise<T> {
    return withRetry(() =>
      this.client.callZome({
        role_name: this.cell,
        zome_name: ZOME,
        fn_name,
        payload,
      }) as Promise<T>,
    );
  }

  scheduleRefresh() {
    if (this.#debounce) clearTimeout(this.#debounce);
    this.#debounce = setTimeout(() => void this.refresh(), 150);
  }

  async refresh() {
    try {
      this.view = await this.call<RoundView>("get_round", this.round);
      this.lastError = null;
      // pick up a settlement the *other* seat completed, once per round
      if ((this.view.settled || this.view.settle_dispute) && this.#historyForRound !== this.round) {
        this.#historyForRound = this.round;
        void this.refreshHistory();
      }
    } catch (e) {
      this.lastError = cleanErr(e);
    } finally {
      this.loading = false;
    }
  }

  private async pollPeers() {
    const tick = async () => {
      try {
        // AppWebsocket.dumpNetworkStats() returns `TransportStats` directly
        // ({ connections, peer_urls, backend }); the Admin socket wraps it in
        // `{ transport_stats, ... }`. Read either.
        const s = (await (
          this.client as unknown as {
            dumpNetworkStats: () => Promise<{
              connections?: unknown[];
              transport_stats?: { connections?: unknown[] };
            }>;
          }
        ).dumpNetworkStats()) as {
          connections?: unknown[];
          transport_stats?: { connections?: unknown[] };
        };
        const conns = s?.connections ?? s?.transport_stats?.connections;
        this.peers = Array.isArray(conns) ? conns.length : 0;
      } catch {
        this.peers = null; // -> header shows "syncing…"
      }
      setTimeout(tick, 6000);
    };
    void tick();
  }

  // ---- player actions --------------------------------------------------

  async placeBet(amount: number) {
    const v = this.view;
    if (!v?.commit_hash) throw new Error("no shoe committed yet");
    await this.act("place_bet", {
      round: this.round,
      amount,
      commit: v.commit_hash,
      // `cut_seed` (our half of the shuffle) is left out: the conductor draws it
      // from its own secure randomness.
    });
  }

  async move(action: ActKind) {
    const v = this.view;
    if (!v?.bet_hash) throw new Error("no bet placed");
    const step = v.actions.length;
    await this.act("player_move", {
      round: this.round,
      step,
      action,
      bet: v.bet_hash,
    });
  }

  async settleClaim() {
    const v = this.view;
    if (!v?.commit_hash || !v?.bet_hash) throw new Error("nothing to settle");
    await this.act("settle_claim", {
      round: this.round,
      commit: v.commit_hash,
      bet: v.bet_hash,
    });
  }

  // ---- dealer (used by the bundled house bot / a manual dealer) --------

  async dealerAdvance(): Promise<DealerStep> {
    return this.call<DealerStep>("dealer_advance", this.round);
  }

  async commitShoe(seed?: Uint8Array) {
    const s = seed ?? crypto.getRandomValues(new Uint8Array(32));
    await this.act("commit_shoe", { round: this.round, seed: Array.from(s) });
  }

  // ---- shared --------------------------------------------------------

  private async act(fn_name: string, payload: unknown) {
    this.pending = "Published locally — propagating to peers…";
    try {
      await this.call(fn_name, payload);
      await this.refresh();
      if (fn_name === "settle_claim") void this.refreshHistory();
    } catch (e) {
      this.lastError = cleanErr(e);
      throw e;
    } finally {
      setTimeout(() => (this.pending = null), 1500);
    }
  }

  nextRound() {
    this.round += 1;
    this.view = null;
    void this.refresh();
    void this.refreshHistory();
  }
}

/** Unwrap a Holochain `Guest("…")` error to its bare message (brief §4.6). */
function cleanErr(e: unknown): string {
  const s = String((e as Error)?.message ?? e);
  const m = s.match(/Guest\("([^"]+)"\)/);
  return m ? m[1] : s;
}
