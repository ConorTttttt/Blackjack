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
  decodeHashFromBase64,
  encodeHashToBase64,
} from "@holochain/client";
import {
  CODE_LENGTH,
  GAMES,
  MAX_PLAYERS,
  caller,
  closeCell,
  closeOldLobbies,
  currentRound,
  dealerOnline,
  findTable,
  gatherPeers,
  gameOfCode,
  gameOfView,
  leaveOldSeats,
  leaveSeat,
  offersAround,
  openLobby,
  owesSeed,
  openTable,
  takeTurns,
  type Offer,
} from "./matchmaking.mjs";
import { party } from "./party.svelte";
import { openPractice } from "./practice";
import type {
  ActKind,
  CoupView,
  GameId,
  History,
  HoldemAction,
  HoldemView,
  RoundView,
  Stake,
} from "./types";

/**
 * Human-shareable game code: 12 chars (60 bits), no easily-confused glyphs,
 * after the letter that says which game it is (none for Blackjack).
 * The code is the only thing keeping strangers off a private table, so it has
 * to be too long to guess.
 */
const CODE_ALPHABET = "ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
export function newCode(game: GameId): string {
  const bytes = crypto.getRandomValues(new Uint8Array(CODE_LENGTH));
  return GAMES[game].code + Array.from(bytes, (b) => CODE_ALPHABET[b % CODE_ALPHABET.length]).join("");
}
/** The `cell` of a table where the computer deals: it is in the page, not in Holochain. */
const PRACTICE = "practice";
/** Where we sit, kept for when the party opens the app again. */
const SEAT = "bj:seat";

function normCode(c: string): string {
  return c.trim().toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, CODE_LENGTH + 1);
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
  #client: AppClient | null;
  myPubKeyB64 = $state("");

  /** the clone we are seated at (`"table.N"`) or `PRACTICE`, or null while in the lobby */
  cell = $state<string | null>(null);
  /** set while waiting for a seat; `code` for a private game */
  searching = $state<{
    code: string | null;
    hosting?: { size: number; waiting: number };
    /** whose table we have asked to join */
    asked?: Uint8Array | null;
  } | null>(null);
  /** in a party: the tables the others have open */
  offers = $state<Offer[]>([]);
  /** open the table we are gathering players for, full or not */
  startNow = $state(false);

  round = $state(0);
  /** the round at a Blackjack table... */
  view = $state<RoundView | null>(null);
  /** ...or at one of the other games */
  coup = $state<CoupView | null>(null);
  holdem = $state<HoldemView | null>(null);
  /** Hold'em: do not ask for cards in the next hand */
  sittingOut = $state(false);
  /** what is played where we sit, or was last looked for */
  game = $state<GameId>("blackjack");
  history = $state<History | null>(null);
  /** the result has been played out on the table; until then the credits keep quiet */
  shown = $state(false);
  loading = $state(true);
  /** the dealer has stopped answering */
  dealerAway = $state(false);
  peers = $state<number | null>(null);
  /** transient "published locally — propagating" note under an action */
  pending = $state<string | null>(null);
  lastError = $state<string | null>(null);

  /** how to call the practice table we are at */
  #practice: ((fn: string, payload: unknown) => Promise<unknown>) | null = null;
  #debounce: ReturnType<typeof setTimeout> | null = null;
  #search = 0;
  #misses = 0;
  /** the cell whose dealer we are waiting to hear from */
  #asking: string | null = null;
  /** a Hold'em table is being tended; `again` if there may be more to do */
  #tending: { again: boolean } | null = null;
  /** the moment in the hand we last chose what to do at */
  #decided: string | null = null;

  private constructor(client: AppClient | null) {
    this.#client = client;
  }

  get client(): AppClient {
    if (!this.#client) throw new Error("not connected to Holochain");
    return this.#client;
  }

  /** There are others to play with; without Holochain there is only practice. */
  get online(): boolean {
    return this.#client !== null;
  }

  /** The computer deals, and nobody else is at the table. */
  get practising(): boolean {
    return this.cell === PRACTICE;
  }

  /** Just the practice tables, for when there is no Holochain to connect to. */
  static offline(): Table {
    const t = new Table(null);
    t.loading = false;
    return t;
  }

  static async connect(): Promise<Table> {
    const client = (await party.connect()) ?? (await AppWebsocket.connect());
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

    // ?table=<clone id> -> back to our seat after a reload
    const params = new URLSearchParams(location.search);
    const seat = params.get("table") ?? (party.here ? localStorage.getItem(SEAT) : null);
    const join = params.get("join");
    // Before anything reopens one of them.
    await closeOldLobbies(client).catch(() => {});
    if (seat) {
      try {
        await t.sitAt(seat);
        // Whoever reloads the page may only be looking in.
        t.sittingOut = true;
      } catch (e) {
        t.lastError = cleanErr(e);
      }
    } else if (join) {
      void t.joinGame(join).catch((e) => (t.lastError = cleanErr(e)));
    }

    void leaveOldSeats(client, t.cell).catch(() => {});

    // The table signals every change, but a signal can be lost, or arrive ahead
    // of the entry it is about, so poll `get_round` on a timer as well.
    t.pollView();
    t.watchDealer();
    if (party.here) t.watchOffers();
    await t.refresh();
    void t.refreshHistory();
    return t;
  }

  // ---- finding a table ----------------------------------------------

  /**
   * Wait for a seat: at a friend's table given its `code`, else at any. In a game
   * without a dealer, `size` opens the table with that `code` ourselves. In a party,
   * whoever opens a table says when it starts.
   */
  async find(game: GameId, code: string | null = null, size?: number) {
    this.game = game;
    const search = ++this.#search;
    const cancelled = () => search !== this.#search;
    const hold = party.here && !code;
    const hosting =
      size || (hold && GAMES[game].peers) ? { size: size ?? MAX_PLAYERS + 1, waiting: 0 } : undefined;
    this.searching = { code, hosting };
    this.startNow = false;
    this.lastError = null;
    let lobby: string | null = null;
    try {
      lobby = await openLobby(this.client, code, game);
      const zome = caller(this.client, lobby);
      const search = {
        call: (fn: string, payload: unknown) => withRetry(() => zome(fn, payload)),
        me: this.myPubKeyB64,
        code,
        cancelled,
        hold,
        onAsked: (by: Uint8Array | null) => {
          if (this.searching && !cancelled()) this.searching.asked = by;
        },
      };
      const gather = GAMES[game].peers && (hosting || !code);
      const spec = await (gather
        ? gatherPeers({
            ...search,
            size,
            startNow: () => this.startNow,
            onWaiting: (waiting) => {
              if (waiting === 0 && !cancelled()) this.startNow = false;
              if (this.searching?.hosting && !cancelled()) this.searching.hosting.waiting = waiting;
            },
          })
        : findTable({ ...search, game }));
      if (spec && !cancelled()) await this.sitAt(await openTable(this.client, spec, game));
    } finally {
      if (!cancelled()) this.searching = null;
      // Done with a private lobby, unless a newer search is in it.
      if (code && lobby && this.searching?.code !== code) {
        void closeCell(this.client, lobby).catch(() => {});
      }
    }
  }

  cancelSearch() {
    this.#search++;
    this.searching = null;
  }

  /**
   * Sit down at a table of our own, where the computer deals, or at Hold'em has `bots`
   * players.
   */
  async practise(game: GameId, bots?: number) {
    this.cancelSearch();
    const me = this.myPubKeyB64 ? decodeHashFromBase64(this.myPubKeyB64) : new Uint8Array(39);
    this.#practice = await openPractice(game, me, bots);
    this.game = game;
    this.cell = PRACTICE;
    this.sittingOut = false;
    this.dealerAway = false;
    this.round = 0;
    this.lastError = null;
    this.clearRound();
    this.history = null;
    await this.refresh();
    await this.refreshHistory();
  }

  private async sitAt(cell: string) {
    const zome = caller(this.client, cell);
    const round = await currentRound(zome);
    this.game = gameOfView(await zome("get_round", round));
    this.cell = cell;
    this.dealerAway = false;
    this.#misses = 0;
    this.round = round;
    this.sittingOut = false;
    this.clearRound();
    this.history = null;
    this.setUrl("table", cell);
    await this.refresh();
    void this.refreshHistory();
  }

  /** Back to the lobby. A hand left unfinished will stand on what it has. */
  leaveTable() {
    if (this.cell && !this.practising) void leaveSeat(this.client, this.cell, this.round).catch(() => {});
    this.cell = null;
    this.dealerAway = false;
    this.clearRound();
    this.history = null;
    this.setUrl("table", null);
  }

  private clearRound() {
    this.view = null;
    this.coup = null;
    this.holdem = null;
    this.shown = false;
    this.#decided = null; // the next table may have a moment just like it
  }

  private setUrl(key: "table" | "join", value: string | null) {
    const url = new URL(location.href);
    url.searchParams.delete("table");
    url.searchParams.delete("join");
    if (value) url.searchParams.set(key, value);
    history.replaceState(null, "", url);
    if (!party.here || key !== "table") return;
    // The party opens the app at the same address every time.
    if (value) localStorage.setItem(SEAT, value);
    else localStorage.removeItem(SEAT);
  }

  /** Join a private game by its code. */
  async joinGame(codeInput: string) {
    const code = normCode(codeInput);
    if (!code) throw new Error("enter a game code");
    const game = gameOfCode(code);
    if (!game) throw new Error("that is not a game code");
    await this.find(game, code);
  }

  shareLink(code: string): string {
    const u = new URL(location.href);
    u.searchParams.delete("table");
    u.searchParams.set("join", code);
    return u.toString();
  }

  async refreshHistory() {
    if (!this.cell) return;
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

  /** See who in the party has a table open, while we have none. */
  private watchOffers() {
    const tick = async () => {
      if (!this.cell && !this.searching) {
        this.offers = await offersAround(this.client).catch(() => this.offers);
      }
      setTimeout(tick, 3000);
    };
    void tick();
  }

  /** Ask after the dealer every few seconds; two misses in a row count as gone. */
  private watchDealer() {
    const tick = () => {
      const cell = this.cell;
      if (!cell || this.practising) return;
      const heard = (online: boolean) => {
        if (cell !== this.cell) return;
        this.#misses = online ? 0 : this.#misses + 1;
        this.dealerAway = this.#misses >= 2;
      };
      if (this.#asking === cell) return heard(false); // still no answer
      this.#asking = cell;
      dealerOnline(this.client, cell)
        .then(heard)
        .catch(() => {}) // our own trouble says nothing about the dealer
        .finally(() => {
          if (this.#asking === cell) this.#asking = null;
        });
    };
    setInterval(tick, 5000);
  }

  private async call<T>(fn_name: string, payload: unknown): Promise<T> {
    const cell = this.cell;
    if (!cell) throw new Error("not at a table");
    if (this.practising && this.#practice) return (await this.#practice(fn_name, payload)) as T;
    return withRetry(() => caller(this.client, cell)(fn_name, payload) as Promise<T>);
  }

  scheduleRefresh() {
    if (this.#debounce) clearTimeout(this.#debounce);
    this.#debounce = setTimeout(() => void this.refresh(), 150);
  }

  async refresh() {
    if (!this.cell) {
      this.loading = false;
      return;
    }
    if (this.game === "holdem") return this.tendHoldem();
    const { cell, round } = this;
    try {
      const view = await this.call<RoundView | CoupView>("get_round", round);
      if (cell !== this.cell || round !== this.round) return; // moved on meanwhile
      if ("game" in view) this.coup = view;
      else this.view = view;
      this.lastError = null;
      if (owesSeed(view)) {
        // Nothing for the person to decide.
        const opened = await this.call<boolean>("player_advance", round);
        if (opened && view.phase === "settled") {
          void this.refreshHistory(); // it has the bet as lost
          return this.scheduleRefresh();
        }
      }
      // The history can trail the table, so ask until it has this round.
      if (
        view.phase === "settled" &&
        (this.shown || !("game" in view)) &&
        !this.history?.rounds.some((r) => r.round === round && r.settled)
      ) {
        void this.refreshHistory();
      }
    } catch (e) {
      this.lastError = cleanErr(e);
    } finally {
      this.loading = false;
    }
  }

  /**
   * At Hold'em every player's app has work to do, shuffling and decrypting, so
   * looking at the table and doing that go together. One pass at a time.
   */
  private async tendHoldem() {
    if (this.#tending) {
      this.#tending.again = true;
      return;
    }
    const tending = (this.#tending = { again: false });
    const { cell, round } = this;
    try {
      const call = (fn: string, payload: unknown) => this.call<unknown>(fn, payload);
      const before = this.holdem;
      const did = await takeTurns(call, round, !this.sittingOut);
      if (cell !== this.cell || round !== this.round) return;
      // It has acted for us, so we may have gone: play no further hands.
      if (did && before?.options && Date.now() >= (before.deadline ?? Infinity)) {
        this.sittingOut = true;
      }
      // A hand cannot start until somebody has written down how the last one ended.
      if (!did && round > 0 && this.holdem?.phase === "waiting") {
        await call("advance", { round: round - 1, deal_me_in: false });
      }
      const view = await this.call<HoldemView>("get_round", round);
      if (cell !== this.cell || round !== this.round) return;
      // Read before our choice went through: do not ask again.
      if (moment(round, view) === this.#decided) view.options = null;
      this.holdem = view;
      this.lastError = null;
      if (view.phase === "settled" && !this.history?.rounds.some((r) => r.round === round)) {
        void this.refreshHistory();
      }
      // The computer players take their time, and nothing tells us when they are done.
      if (this.practising && !view.options && view.phase !== "settled") this.scheduleRefresh();
    } catch (e) {
      this.lastError = cleanErr(e);
    } finally {
      this.loading = false;
      this.#tending = null;
      if (tending.again) this.scheduleRefresh();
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

  /** A Blackjack bet is an amount; in the other games it is chips on spots. */
  async placeBet(bet: number | Stake[]) {
    const wager = typeof bet === "number" ? { amount: bet } : { stakes: bet };
    await this.act("place_bet", { round: this.round, ...wager });
  }

  async move(action: ActKind) {
    const v = this.view;
    const seat = v?.my_seat == null ? null : v.seats[v.my_seat];
    if (!seat) throw new Error("you have no hand in this round");
    await this.act("player_move", { round: this.round, step: seat.step, action });
  }

  /** Poker: play the hand, staking the ante again, or fold it. */
  async decide(play: boolean) {
    await this.act("decide", { round: this.round, play });
  }

  /** Hold'em: fold, check, call or raise. */
  async bet(action: HoldemAction) {
    const { round } = this;
    if (this.holdem) {
      this.#decided = moment(round, this.holdem);
      this.holdem.options = null; // nothing more to press
    }
    try {
      await this.act("act", { round, action });
    } catch (e) {
      this.#decided = null;
      throw e;
    }
  }

  /** The dealer ran out of time: every bet on the table is paid. */
  async claimDefault() {
    await this.act("claim_default", this.round);
  }

  // ---- shared --------------------------------------------------------

  private async act(fn_name: string, payload: unknown) {
    if (!this.practising) this.pending = "Published locally — propagating to peers…";
    try {
      await this.call(fn_name, payload);
      await this.refresh();
    } catch (e) {
      this.lastError = cleanErr(e);
      throw e;
    } finally {
      setTimeout(() => (this.pending = null), 1500);
    }
  }

  nextRound() {
    this.round += 1;
    this.clearRound();
    void this.refresh();
    void this.refreshHistory();
  }
}

/** Tells our turns at Hold'em apart: nobody gets two on a street with the same pot. */
const moment = (round: number, v: HoldemView) => `${round} ${v.street} ${v.pot}`;

/** Unwrap a Holochain `Guest("…")` error to its bare message (brief §4.6). */
function cleanErr(e: unknown): string {
  const s = String((e as Error)?.message ?? e);
  const m = s.match(/Guest\("([^"]+)"\)/);
  return m ? m[1] : s;
}
