/*
 * Playing inside Game Hub, where the app belongs to a party: everybody in it shares
 * one lobby, and already has a name. Outside Game Hub there is no party.
 */
import { WeaveClient, isWeaveContext } from "@theweave/api";
import { decodeHashFromBase64, encodeHashToBase64, type AppClient } from "@holochain/client";
import { shortHash } from "./hash";

const LOOK_AGAIN_MS = 5000;

class Party {
  /** we are in a party, so there are no strangers to keep out */
  here = $state(false);
  /** by agent key, `uhCAk…` */
  #names = $state<Record<string, string>>({});
  #wanted = new Set<string>();
  #find: ((key: string) => Promise<string | undefined>) | null = null;

  /** The connection that the party gives us, or null outside one. */
  async connect(): Promise<AppClient | null> {
    if (!isWeaveContext()) return null;
    const weave = await WeaveClient.connect();
    if (weave.renderInfo.type !== "applet-view") throw new Error("Open the games from your party.");
    const { appletClient, profilesClient } = weave.renderInfo;
    this.#find = async (key) =>
      (await profilesClient.getAgentProfile(decodeHashFromBase64(key)))?.entry.nickname.trim();
    // The host makes the clones, so that it can sign for them.
    appletClient.createCloneCell = (req) => weave.createCloneCell(req, false);
    appletClient.enableCloneCell = (req) => weave.enableCloneCell(req);
    appletClient.disableCloneCell = (req) => weave.disableCloneCell(req);
    this.here = true;
    // A name can arrive after the player does.
    setInterval(() => this.#wanted.forEach((key) => void this.#look(key)), LOOK_AGAIN_MS);
    return appletClient;
  }

  /** What to call a player: their name in the party, else the start of their key. */
  nameOf(player: Uint8Array | string, unnamed: (key: string) => string = (key) => shortHash(key)) {
    const key = typeof player === "string" ? player : encodeHashToBase64(player);
    const name = this.#names[key];
    if (!name && this.#find && !this.#wanted.has(key)) {
      this.#wanted.add(key);
      void this.#look(key);
    }
    return name || unnamed(key);
  }

  async #look(key: string) {
    const name = await this.#find?.(key).catch(() => undefined);
    if (!name) return;
    this.#names[key] = name;
    this.#wanted.delete(key);
  }
}

export const party = new Party();
