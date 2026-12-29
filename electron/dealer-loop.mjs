/*
 * The computer dealer, to run inside Kangaroo's Electron *main* process.
 *
 * Kangaroo installs the player app ("blackjack") and hands the renderer an
 * authenticated AppWebsocket. For "Play the house" the main process installs a
 * SECOND app instance with its own fresh agent ("blackjack-house") — the dealer
 * is a distinct Holochain agent, as it must be (shoe secret-keeper + ledger
 * counterparty) — and runs the `dealer_advance` loop against it.
 *
 * Wire-up in Kangaroo's main:
 *
 *   import { startHouseBot } from "../dealer-loop.mjs";
 *   // after the conductor is up and the admin ws is known:
 *   ipcMain.handle("start-house", () =>
 *     startHouseBot({ adminUrl: `ws://127.0.0.1:${adminPort}`, happPath }));
 *
 * and in the preload: `contextBridge.exposeInMainWorld("house", {
 *   start: () => ipcRenderer.invoke("start-house") })`, called from
 *   NewTableDialog's "Play the house".
 */

import { AdminWebsocket, AppWebsocket } from "@holochain/client";

const ROLE = "table";
const ZOME = "table";
const HOUSE_APP_ID = "blackjack-house";

let running = false;

/**
 * @param {{ adminUrl: string, happPath: string }} opts
 *   `happPath` — the plain `.happ` (unzip it out of the `.webhapp`, or ship it
 *   alongside). Kangaroo already has it on disk.
 */
export async function startHouseBot({ adminUrl, happPath }) {
  if (running) return;
  running = true;

  const admin = await AdminWebsocket.connect({ url: new URL(adminUrl) });

  const apps = await admin.listApps({});
  if (!apps.some((a) => a.installed_app_id === HOUSE_APP_ID)) {
    const agent_key = await admin.generateAgentPubKey();
    await admin.installApp({
      installed_app_id: HOUSE_APP_ID,
      agent_key,
      path: happPath,
      membrane_proofs: {},
    });
    await admin.enableApp({ installed_app_id: HOUSE_APP_ID });
  }

  const ifaces = await admin.listAppInterfaces();
  const port = ifaces[0]?.port ?? (await admin.attachAppInterface({})).port;
  const { token } = await admin.issueAppAuthenticationToken({
    installed_app_id: HOUSE_APP_ID,
  });
  const app = await AppWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${port}`),
    token,
  });

  const call = (fn_name, payload) =>
    app.callZome({ role_name: ROLE, zome_name: ZOME, fn_name, payload });

  let round = 0;
  const tick = async () => {
    if (!running) return;
    try {
      for (let i = 0; i < 40; i++) {
        const step = await call("dealer_advance", round);
        if (step.step === "idle" || step.step === "waiting_on_player") break;
      }
      const view = await call("get_round", round);
      if (view.settled) round += 1;
    } catch (e) {
      console.error("[house]", e?.message ?? e); // IncompleteCommit etc. — retry
    }
    setTimeout(tick, 1200);
  };
  tick();
}

export function stopHouseBot() {
  running = false;
}
