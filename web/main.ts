/**
 * Browser entry point for the player seat.
 *
 *   http://localhost:5173/?game=g1&relay=/ip4/127.0.0.1/udp/9000/webrtc-direct/certhash/…/p2p/…
 *
 * `npm run relay` prints a ready-made link. The relay multiaddr is remembered
 * in localStorage, so later visits only need `?game=`.
 */

import { parseLogLevel } from "../src/args.js";
import { TableEngine } from "../src/table-engine.js";
import { BrowserTableClient } from "./table-client.js";
import { esc } from "./esc.js";
import { mountUI } from "./ui.js";

const app = document.getElementById("app")!;
const params = new URLSearchParams(location.search);
const gameId = params.get("game") ?? "g1";
const relayKey = `blackjack:relay:${gameId}`;
const relayFromUrl = params.get("relay");
if (relayFromUrl) localStorage.setItem(relayKey, relayFromUrl);
const relay = relayFromUrl ?? localStorage.getItem(relayKey);

if (!relay) {
  renderSetup();
} else {
  void boot(relay).catch((err) => {
    console.error(err);
    renderError(err);
  });
}

async function boot(relayAddr: string): Promise<void> {
  renderConnecting();

  const client = await BrowserTableClient.start({
    gameId,
    relays: [relayAddr],
    keyStorageKey: `blackjack:key:${gameId}`,
    logLevel: parseLogLevel(params.get("log") ?? undefined),
  });

  const engine = new TableEngine(client as never, gameId, { role: "player" }, {
    onIssue: (i) => console.warn("[table]", i),
  });

  await engine.primeShoes();
  client.onChange(() => engine.react());
  engine.react();

  // Exposed for debugging from the devtools console:
  //   __bj.client.relayConnected
  //   __bj.client.connectedAgents()
  //   __bj.engine.state()
  (window as unknown as { __bj: unknown }).__bj = { client, engine };

  const rerender = mountUI(app, engine, () => ({
    relay: client.relayConnected,
    dealer: client.connectedAgents().length > 0,
  }));

  client.onChange(rerender);
  setInterval(rerender, 1000);

  window.addEventListener("beforeunload", () => void client.shutdown());
}

/* ---------- pre-game screens ---------- */

function shell(inner: string): void {
  app.innerHTML = `
    <div class="min-h-screen flex items-center justify-center p-6">
      <div class="w-[min(92vw,460px)] rounded-2xl bg-surface-container-high border border-outline-variant/50 shadow-2xl p-7 flex flex-col gap-4">
        <div class="flex items-center gap-3">
          <div class="w-10 h-10 rounded-xl bg-primary-container flex items-center justify-center text-on-primary-container">
            <span class="material-symbols-outlined">playing_cards</span>
          </div>
          <div class="flex flex-col leading-none">
            <span class="font-display text-2xl text-primary">Cyan Royale</span>
            <span class="text-[10px] uppercase tracking-[0.2em] text-secondary">Blackjack over Peerkit</span>
          </div>
        </div>
        ${inner}
      </div>
    </div>`;
}

function renderSetup(): void {
  shell(`
    <p class="text-sm text-on-surface-variant">
      Start a relay and a dealer in a terminal, then paste the relay address the
      relay printed:
    </p>
    <pre class="text-[11px] bg-surface-container rounded-lg p-3 overflow-x-auto text-on-surface-variant">npm run relay -- --game ${esc(gameId)}
npm run deal  -- --game ${esc(gameId)} --profile house</pre>
    <input id="relay-in" placeholder="/ip4/127.0.0.1/udp/9000/webrtc-direct/certhash/…/p2p/…"
      class="w-full px-3 py-2 rounded-lg bg-surface-container border border-outline-variant/50 text-sm outline-none focus:border-primary" />
    <button id="relay-go" class="px-5 py-2.5 rounded-xl bg-secondary text-on-secondary font-bold uppercase tracking-wider text-sm">
      Join table
    </button>
  `);
  const input = document.getElementById("relay-in") as HTMLInputElement;
  document.getElementById("relay-go")!.addEventListener("click", () => {
    const v = input.value.trim();
    if (!v) return;
    localStorage.setItem(relayKey, v);
    location.search = `?game=${encodeURIComponent(gameId)}`;
  });
}

function renderConnecting(): void {
  shell(`
    <div class="flex items-center gap-3 text-on-surface-variant">
      <span class="material-symbols-outlined animate-spin text-primary">progressActivity</span>
      <span class="text-sm">Connecting to the relay and dealer…</span>
    </div>
    <p class="text-[11px] text-on-surface-variant/70">
      Game <code class="text-primary">${esc(gameId)}</code>. This needs a running relay and a dealer seat.
    </p>
  `);
}

function renderError(err: unknown): void {
  shell(`
    <div class="flex items-center gap-2 text-error">
      <span class="material-symbols-outlined">error</span>
      <span class="text-sm font-semibold">Could not join the table</span>
    </div>
    <pre class="text-[11px] bg-surface-container rounded-lg p-3 overflow-x-auto text-error">${esc(
      String((err as Error)?.message ?? err),
    )}</pre>
    <button id="relay-reset"
      class="px-5 py-2.5 rounded-xl bg-surface-container text-on-surface font-bold uppercase tracking-wider text-sm">
      Reset relay address
    </button>
  `);
  document.getElementById("relay-reset")!.addEventListener("click", () => {
    localStorage.removeItem(relayKey);
    location.search = `?game=${encodeURIComponent(gameId)}`;
  });
}
