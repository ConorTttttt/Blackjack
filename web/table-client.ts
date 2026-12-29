/**
 * The browser player's Peerkit seat.
 *
 * A near-copy of `src/peerkit-client.ts`, with two swaps for the browser:
 *  - identity is persisted in `localStorage`, not a `0600` key file;
 *  - the libp2p node is built here (WebRTC + circuit-relay-v2 client) and handed
 *    to Peerkit through `withTransportFactory`, instead of Peerkit's Node
 *    factory which also pulls in a TCP/relay-server listener path.
 *
 * The wire protocol, access handshake, and blob replication are byte-identical
 * to the terminal client, so a browser player and a Node dealer share one table.
 */

import { configure, getConsoleSink, type LogLevel } from "@logtape/logtape";
import type { AgentId } from "@peerkit/api";
import { PeerkitNodeBuilder, type PeerkitNode } from "@peerkit/peerkit";
import { AuthoredDataPush } from "@peerkit/authored-data-push";
import { AuthoredDataSync, FullReplicationPolicy } from "@peerkit/authored-data-pull";
import { TransportLibp2p, webRtcDirectDnsResolver } from "@peerkit/transport-libp2p-core";
import { noise } from "@chainsafe/libp2p-noise";
import { yamux } from "@chainsafe/libp2p-yamux";
import { circuitRelayTransport } from "@libp2p/circuit-relay-v2";
import { dcutr } from "@libp2p/dcutr";
import { identify } from "@libp2p/identify";
import { webRTC, webRTCDirect } from "@libp2p/webrtc";
import { bytesToHex } from "@noble/hashes/utils.js";
import { createLibp2p, dnsaddrResolver } from "libp2p";

import type { GameBlob, Unsigned } from "../src/blob-types.js";
import { canonicalJson, sha256Bytes, signingBytes } from "../src/crypto.js";
import { decodeBlob } from "../src/game-state.js";
import { ObservableBlobStore } from "../src/observable-blob-store.js";
import { LocalStorageAgentKeyStore } from "./keystore.js";

export type BrowserClientOptions = {
  gameId: string;
  relays: string[];
  /** localStorage key under which this seat's private key is kept. */
  keyStorageKey: string;
  pullIntervalMs?: number;
  logLevel?: LogLevel | "silent";
};

/** Same network key the terminal client derives — this is what closes the table. */
export function networkKeyFor(gameId: string): Uint8Array {
  return sha256Bytes(new TextEncoder().encode(`blackjack:${gameId}`));
}

function bytesEqual(a: Uint8Array, b: Uint8Array): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function nodeAccessHandler(gameKey: Uint8Array) {
  return async (_nodeId: string, bytes: Uint8Array): Promise<boolean> =>
    bytes.length === 0 || bytesEqual(bytes, gameKey);
}

let loggingConfigured = false;
async function configureLogging(level: LogLevel | "silent"): Promise<void> {
  if (loggingConfigured) return;
  loggingConfigured = true;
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

/** Build a browser libp2p node and wrap it in Peerkit's platform transport. */
// eslint-disable-next-line @typescript-eslint/no-explicit-any
async function browserNodeFactory(options: any): Promise<TransportLibp2p> {
  const iceServers = (options.iceServerUrls as string[] | undefined)?.map((urls) => ({ urls })) ?? [
    { urls: "stun:stun.cloudflare.com:3478" },
    { urls: "stun:stun.l.google.com:19302" },
  ];

  const libp2p = await createLibp2p({
    start: false,
    transports: [
      webRTC({ rtcConfiguration: { iceServers } }),
      webRTCDirect(),
      circuitRelayTransport(),
    ],
    connectionEncrypters: [noise()],
    streamMuxers: [yamux()],
    services: { identify: identify(), dcutr: dcutr() },
    connectionManager: {
      resolvers: { dnsaddr: dnsaddrResolver, webRtcDirect: webRtcDirectDnsResolver },
    },
    // Reserve a slot on the relay and accept inbound WebRTC upgrades through it.
    addresses: { listen: ["/p2p-circuit", "/webrtc"] },
  });

  const transport = new TransportLibp2p(libp2p, options);
  await libp2p.start();
  if (options.bootstrapRelays?.length) void transport.connectToRelays(options.bootstrapRelays);
  return transport;
}

export class BrowserTableClient {
  private readonly listeners = new Set<() => void>();
  private readonly blobIndex = new Map<string, GameBlob>();
  private sweepTimer: ReturnType<typeof setInterval> | null = null;
  private relayUp = false;

  private constructor(
    readonly node: PeerkitNode,
    private readonly sync: AuthoredDataSync,
    private readonly push: AuthoredDataPush,
    private readonly store: ObservableBlobStore,
    private readonly gameId: string,
  ) {}

  static async start(options: BrowserClientOptions): Promise<BrowserTableClient> {
    await configureLogging(options.logLevel ?? "silent");

    const accessBytes = networkKeyFor(options.gameId);
    const store = new ObservableBlobStore(new FullReplicationPolicy());
    const push = new AuthoredDataPush(store);
    const sync = new AuthoredDataSync(
      store,
      new FullReplicationPolicy(),
      options.pullIntervalMs ?? 2_000,
    );

    let client: BrowserTableClient | undefined;

    const node = await new PeerkitNodeBuilder({
      agentKeyStore: new LocalStorageAgentKeyStore(options.keyStorageKey),
      networkAccessHandler: nodeAccessHandler(accessBytes),
      messageHandler: async () => {},
    })
      .withNetworkAccessBytes(accessBytes)
      .withBootstrapRelays(options.relays)
      .withTransportFactory(browserNodeFactory)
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
      .withRelayConnectedObserver(() => {
        if (client) {
          client.relayUp = true;
          client.emit();
        }
      })
      .build();

    client = new BrowserTableClient(node, sync, push, store, options.gameId);
    client.attach();
    return client;
  }

  private attach(): void {
    this.store.onBlob((entry) => {
      const blob = decodeBlob(entry.blob);
      if (blob === null || blob.gameId !== this.gameId) return;
      this.blobIndex.set(bytesToHex(entry.hash), blob);
      this.emit();
    });

    this.sweepTimer = setInterval(() => {
      void this.dialAll(this.node.agentStore.getAll().map((a) => a.agentId));
    }, 3_000);
  }

  private async sendBacklogTo(agentId: AgentId): Promise<void> {
    const authored = this.store.getByAuthorSince(this.node.ownAgentId, 0);
    if (authored.length === 0) return;
    try {
      await this.push.pushToPeer(
        agentId,
        authored.map((entry) => ({ blob: entry.blob, authoredAt: entry.authoredAt })),
      );
    } catch {
      // The periodic pull remains the backstop.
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
        // The next sweep tries again.
      }
    }
  }

  get agentId(): string {
    return this.node.ownAgentId;
  }

  get relayConnected(): boolean {
    return this.relayUp;
  }

  connectedAgents(): string[] {
    return this.node.getConnectedAgents().filter((id) => id !== this.agentId);
  }

  getBlobs(): GameBlob[] {
    return [...this.blobIndex.values()];
  }

  publish<T extends GameBlob>(unsigned: Unsigned<T>): T {
    const signature = bytesToHex(
      this.node.keyPair.sign(signingBytes(unsigned as Unsigned<GameBlob>)),
    );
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
