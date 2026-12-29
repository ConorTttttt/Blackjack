/*
 * Headless computer dealer for dev / CI.
 *
 * Connects to a conductor as the dealer agent and loops `dealer_advance` for
 * each round, starting the next hand when one settles. This is the same logic
 * as the `?house` UI window, without a browser — and the shape the Electron
 * main process will run in the packaged app (Phase E).
 *
 *   HC_ADMIN_URL=ws://127.0.0.1:PORT  node ui/scripts/dealer-bot.mjs
 *   # or, if you already have an app port + token:
 *   HC_APP_URL=ws://127.0.0.1:PORT HC_APP_TOKEN=<base64> node ui/scripts/dealer-bot.mjs
 *
 * Optional: HC_APP_ID (default "blackjack"), BOT_ROUND (start round, default 0).
 */

import { AdminWebsocket, AppWebsocket } from "@holochain/client";

const ROLE = "table";
const ZOME = "table";
const APP_ID = process.env.HC_APP_ID ?? "blackjack";

async function connectApp() {
  if (process.env.HC_APP_URL && process.env.HC_APP_TOKEN) {
    return AppWebsocket.connect({
      url: new URL(process.env.HC_APP_URL),
      token: Buffer.from(process.env.HC_APP_TOKEN, "base64"),
    });
  }
  const adminUrl = process.env.HC_ADMIN_URL;
  if (!adminUrl) {
    throw new Error("set HC_ADMIN_URL (or HC_APP_URL + HC_APP_TOKEN)");
  }
  const admin = await AdminWebsocket.connect({ url: new URL(adminUrl) });
  const ifaces = await admin.listAppInterfaces();
  const port =
    ifaces[0]?.port ?? (await admin.attachAppInterface({})).port;
  const { token } = await admin.issueAppAuthenticationToken({
    installed_app_id: APP_ID,
  });
  return AppWebsocket.connect({
    url: new URL(`ws://127.0.0.1:${port}`),
    token,
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  const app = await connectApp();
  let round = Number(process.env.BOT_ROUND ?? 0);
  console.log(`dealer bot online — app "${APP_ID}", round ${round}`);

  const call = (fn_name, payload) =>
    app.callZome({ role_name: ROLE, zome_name: ZOME, fn_name, payload });

  for (;;) {
    try {
      let acted = false;
      for (let i = 0; i < 40; i++) {
        const step = await call("dealer_advance", round);
        if (step.step === "idle" || step.step === "waiting_on_player") break;
        acted = true;
        console.log(
          `round ${round}: ${step.step === "dealt" ? `dealt seq ${step.seq}` : step.step}`,
        );
      }
      const view = await call("get_round", round);
      if (view.settled) {
        console.log(`round ${round} settled — next hand`);
        round += 1;
      } else if (!acted) {
        // nothing to do; wait for the player
      }
    } catch (e) {
      // IncompleteCommit etc. — just retry next tick
      console.error(`tick error: ${e?.message ?? e}`);
    }
    await sleep(1200);
  }
}

main().catch((e) => {
  console.error(e);
  process.exit(1);
});
