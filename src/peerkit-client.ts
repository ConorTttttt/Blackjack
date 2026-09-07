/**
 * Everything that touches Peerkit lives here.
 *
 * Responsibilities:
 *  - build the node (identity, closed-network access bytes, relay bootstrap)
 *  - run the blob replication modules (push for immediacy, pull for repair)
 *  - dial peers, which Peerkit discovers but does not connect to on its own
 *  - sign and publish game blobs, and keep a local index of the ones that
 *    arrive, since the store can only be queried per author
 *
 * Lifted from Battleship-on-Peerkit; only the network-key namespace and the
 * class name differ.
 */

import { mkdir } from "node:fs/promises";
import { dirname } from "node:path";
import { configure, getConsoleSink, type LogLevel } from "@logtape/logtape";
import type { AgentId } from "@peerkit/api";
import { PeerkitNodeBuilder, type PeerkitNode } from "@peerkit/peerkit";
import { FileAgentKeyStore } from "@peerkit/peerkit/node";
import { AuthoredDataPush } from "@peerkit/authored-data-push";
import {
  AuthoredDataSync,
  FullReplicationPolicy,
} from "@peerkit/authored-data-pull";
import type { GameBlob, Unsigned } from "./blob-types.js";
import { canonicalJson, sha256Bytes, signingBytes } from "./crypto.js";
import { decodeBlob } from "./game-state.js";
import { ObservableBlobStore } from "./observable-blob-store.js";

export type ClientOptions = {
  gameId: string;
  relays: string[];
  keyPath: string;
  pullIntervalMs?: number;
  logLevel?: LogLevel | "silent";
};

/**
 * The shared secret that closes the network. Peers that cannot present the
 * same bytes are rejected during the `/peerkit/access/v1` handshake.
 */
export function networkKeyFor(gameId: string): Uint8Array {
  return sha256Bytes(new TextEncoder().encode(`blackjack:${gameId}`));
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && Buffer.from(a).equals(Buffer.from(b));
}

const AGENT_KEY_LEN = 32;

/** What the relay presents during the handshake — deliberately short. */
export const RELAY_ACCESS_BYTES = new TextEncoder().encode("peerkit-relay");

export function nodeAccessHandler(gameKey: Uint8Array) {
  return async (_nodeId: string, bytes: Uint8Array): Promise<boolean> =>
    bytes.length === 0 || bytesEqual(bytes, gameKey);
}

export function relayAccessHandler(gameKey: Uint8Array) {
  return async (_nodeId: string, bytes: Uint8Array): Promise<boolean> =>
    bytes.length > AGENT_KEY_LEN &&
    bytesEqual(bytes.subarray(AGENT_KEY_LEN), gameKey);
}

let loggingSetup: Promise<void> | null = null;
let loggingLevel: LogLevel | "silent" | null = null;

export function configureLogging(
  level: LogLevel | "silent" = "silent",
): Promise<void> {
  if (loggingSetup !== null && loggingLevel === level) return loggingSetup;
  const previous = loggingSetup ?? Promise.resolve();
  loggingLevel = level;
  loggingSetup = previous.catch(() => undefined).then(() => applyLogging(level));
  return loggingSetup;
}

async function applyLogging(level: LogLevel | "silent"): Promise<void> {
  await configure({
    reset: true,
    sinks: { console: getConsoleSink() },
    loggers:
      level === "silent"
        ? [{ category: [], sinks: [], lowestLevel: null }]
        : [
            { category: [], sinks: ["console"], lowestLevel: level },
            { category: ["logtape", "meta"], sinks: [], lowestLevel: null },
          ],
  });
}

export class TableClient {
  private readonly listeners = new Set<() => void>();
  private readonly blobIndex = new Map<string, GameBlob>();
  private sweepTimer: ReturnType<typeof setInterval> | null = null;

  private constructor(
    readonly node: PeerkitNode,
    private readonly sync: AuthoredDataSync,
    private readonly push: AuthoredDataPush,
    private readonly store: ObservableBlobStore,
    private readonly gameId: string,
  ) {}

  static async start(options: ClientOptions): Promise<TableClient> {
    await configureLogging(options.logLevel ?? "silent");
    await mkdir(dirname(options.keyPath), { recursive: true });

    const accessBytes = networkKeyFor(options.gameId);
    const store = new ObservableBlobStore(new FullReplicationPolicy());
    const push = new AuthoredDataPush(store);
    const sync = new AuthoredDataSync(
      store,
      new FullReplicationPolicy(),
      options.pullIntervalMs ?? 2_000,
    );

    let client: TableClient | undefined;

    const node = await new PeerkitNodeBuilder({
      agentKeyStore: new FileAgentKeyStore(options.keyPath),
      networkAccessHandler: nodeAccessHandler(accessBytes),
      messageHandler: async () => {},
    })
      .withNetworkAccessBytes(accessBytes)
      .withBootstrapRelays(options.relays)
      .withModule(push)
      .withModule(sync)
      .withAgentsReceivedObserver((agentIds) => {
        void client?.dialAll(agentIds);
      })
      .withPeerConnectedObserver((agentId) => {
        client?.emit();
        void client?.sendBacklogTo(agentId);
      })
      .withPeerDisconnectedObserver(() => client?.emit())
      .build();

    client = new TableClient(node, sync, push, store, options.gameId);
    client.attach();
    return client;
  }

  private attach(): void {
    this.store.onBlob((entry) => {
      const blob = decodeBlob(entry.blob);
      if (blob === null || blob.gameId !== this.gameId) return;
      this.blobIndex.set(Buffer.from(entry.hash).toString("hex"), blob);
      this.emit();
    });

    this.sweepTimer = setInterval(() => {
      void this.dialAll(this.node.agentStore.getAll().map((a) => a.agentId));
    }, 3_000);
    this.sweepTimer.unref?.();
  }

  private async sendBacklogTo(agentId: AgentId): Promise<void> {
    const authored = this.store.getByAuthorSince(this.node.ownAgentId, 0);
    if (authored.length === 0) return;
    try {
      await this.push.pushToPeer(
        agentId,
        authored.map((entry) => ({
          blob: entry.blob,
          authoredAt: entry.authoredAt,
        })),
      );
    } catch {
      // The periodic pull remains the backstop if this delivery fails.
    }
  }

  private async dialAll(agentIds: AgentId[]): Promise<void> {
    for (const agentId of agentIds) {
      if (agentId === this.node.ownAgentId) continue;
      if (this.node.isConnected(agentId)) continue;
      const info = this.node.agentStore.get(agentId);
      if (!info || info.addresses.length === 0) continue;
      try {
        await this.node.transport.connect(info.addresses);
        this.emit();
      } catch {
        // Peers come and go; the next sweep tries again.
      }
    }
  }

  get agentId(): string {
    return this.node.ownAgentId;
  }

  connectedAgents(): string[] {
    return this.node.getConnectedAgents().filter((id) => id !== this.agentId);
  }

  getBlobs(): GameBlob[] {
    return [...this.blobIndex.values()];
  }

  publish<T extends GameBlob>(unsigned: Unsigned<T>): T {
    const signature = Buffer.from(
      this.node.keyPair.sign(signingBytes(unsigned as Unsigned<GameBlob>)),
    ).toString("hex");
    const blob = { ...unsigned, signature } as T;
    this.sync.store(new TextEncoder().encode(canonicalJson(blob)));
    return blob;
  }

  onChange(listener: () => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  private emit(): void {
    for (const listener of this.listeners) {
      try {
        listener();
      } catch (error) {
        console.error("state listener threw:", error);
      }
    }
  }

  async shutdown(): Promise<void> {
    if (this.sweepTimer) clearInterval(this.sweepTimer);
    await this.node.shutDown();
  }
}
