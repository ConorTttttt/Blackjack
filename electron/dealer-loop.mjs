/*
 * The computer dealer, to run inside Kangaroo's Electron *main* process.
 *
 * Kangaroo installs the player app ("blackjack") and hands the renderer an
 * authenticated AppWebsocket. For "Play the house" the main process installs a
 * SECOND app instance with its own fresh agent ("blackjack-house") — the dealer
 * is a distinct Holochain agent, as it must be (shoe secret-keeper + ledger
 * counterparty) — and deals to whoever asks in the lobby.
 *
 * Wire-up in Kangaroo's main:
 *
 *   import { startHouseBot } from "../dealer-loop.mjs";
 *   // after the conductor is up and the admin ws is known:
 *   ipcMain.handle("start-house", (_event, game) =>
 *     startHouseBot({ adminUrl: `ws://127.0.0.1:${adminPort}`, happPath, game }));
 *
 * and in the preload: `contextBridge.exposeInMainWorld("house", {
 *   start: (game) => ipcRenderer.invoke("start-house", game) })`, called from
 *   NewTableDialog. `game` is `{ game, code, size }`; no `code` means the public lobby.
 */

import { AdminWebsocket, AppWebsocket } from "@holochain/client";
// Copied from ui/src/lib/ alongside this file — see README.md.
import { runHouse } from "./matchmaking.mjs";

const HOUSE_APP_ID = "blackjack-house";

/** Games already being dealt, by game and code (no code is the public lobby). */
const dealing = new Set();
let connection = null;

/**
 * @param {{ adminUrl: string, happPath: string, game?: { game?: string, code?: string, size?: number } }} opts
 *   `happPath` — the plain `.happ` (unzip it out of the `.webhapp`, or ship it
 *   alongside). Kangaroo already has it on disk.
 */
export async function startHouseBot({ adminUrl, happPath, game }) {
  const kind = game?.game ?? "blackjack";
  const key = `${kind}:${game?.code ?? ""}`;
  if (dealing.has(key)) return;
  dealing.add(key);
  try {
    connection ??= connect(adminUrl, happPath);
    const { admin, client } = await connection;
    await runHouse({
      client,
      game: kind,
      code: game?.code,
      size: game?.size,
      authorize: (cellId) => admin.authorizeSigningCredentials(cellId),
      cancelled: () => !dealing.has(key),
      log: (line) => console.log("[house]", line),
    });
  } catch (e) {
    connection = null;
    console.error("[house]", e?.message ?? e);
  } finally {
    dealing.delete(key);
  }
}

async function connect(adminUrl, happPath) {
  const admin = await AdminWebsocket.connect({
    url: new URL(adminUrl),
    wsClientOptions: { origin: HOUSE_APP_ID },
  });

  const apps = await admin.listApps({});
  if (!apps.some((a) => a.installed_app_id === HOUSE_APP_ID)) {
    const agent_key = await admin.generateAgentPubKey();
    await admin.installApp({
      installed_app_id: HOUSE_APP_ID,
      agent_key,
      source: { type: "path", value: happPath },
    });
    await admin.enableApp({ installed_app_id: HOUSE_APP_ID });
  }

  const ifaces = await admin.listAppInterfaces();
  const port = ifaces[0]?.port ?? (await admin.attachAppInterface({ allowed_origins: "*" })).port;
  const { token } = await admin.issueAppAuthenticationToken({
    installed_app_id: HOUSE_APP_ID,
  });
  const client = await AppWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${port}`),
    wsClientOptions: { origin: HOUSE_APP_ID },
    token,
  });
  return { admin, client };
}

export function stopHouseBot() {
  dealing.clear();
}
