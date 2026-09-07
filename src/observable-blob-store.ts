/**
 * A blob store that reports every blob it takes in, from any source.
 *
 * Peerkit's `IAuthoredDataSyncStore` only offers `onAuthored`, which fires for
 * blobs this node authored — there is no callback for blobs that arrive from a
 * peer, and the store has no way to enumerate or filter blobs except per
 * author. Since the push and pull modules both receive an
 * `IAuthoredDataSyncStore` and call `accept()` on it, wrapping the store is the
 * one place that sees every blob, local or remote, exactly once.
 */

import type { AgentId, Hash, IDataDistributionPolicy } from "@peerkit/api";
import type {
  Blob,
  IAuthoredDataSyncStore,
  StoredBlob,
} from "@peerkit/api/authored-data";
import { MemoryBlobStore } from "@peerkit/data-store";

export type BlobListener = (entry: StoredBlob) => void;

export class ObservableBlobStore implements IAuthoredDataSyncStore {
  private readonly inner: MemoryBlobStore;
  private readonly listeners = new Set<BlobListener>();
  /** Hashes already reported, so pull re-deliveries do not double-fire. */
  private readonly seen = new Set<string>();

  constructor(policy?: IDataDistributionPolicy, maxBlobSize?: number) {
    this.inner = new MemoryBlobStore(policy, maxBlobSize);
  }

  /** Subscribe to every blob entering the store. Returns an unsubscribe fn. */
  onBlob(listener: BlobListener): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  store(blob: Blob, author: AgentId): Hash {
    const hash = this.inner.store(blob, author);
    this.report(hash, blob, author);
    return hash;
  }

  accept(blob: Blob, author: AgentId, authoredAt: number): Hash | null {
    const hash = this.inner.accept(blob, author, authoredAt);
    // A null hash means the distribution policy declined the blob or it was
    // oversized; nothing was stored, so nothing is reported.
    if (hash !== null) this.report(hash, blob, author);
    return hash;
  }

  private report(hash: Hash, blob: Blob, author: AgentId): void {
    const key = Buffer.from(hash).toString("hex");
    if (this.seen.has(key)) return;
    this.seen.add(key);
    const stored = this.inner.get(hash, author);
    const entry: StoredBlob = stored ?? {
      hash,
      blob,
      author,
      authoredAt: Date.now(),
    };
    for (const listener of this.listeners) {
      try {
        listener(entry);
      } catch (error) {
        console.error("blob listener threw:", error);
      }
    }
  }

  // The remainder is pure delegation; the push and pull modules drive these.
  onAuthored(listener: (entry: StoredBlob) => void): () => void {
    return this.inner.onAuthored(listener);
  }
  get(hash: Hash, author: AgentId): StoredBlob | undefined {
    return this.inner.get(hash, author);
  }
  getLastKnownByAuthor(author: AgentId): StoredBlob | undefined {
    return this.inner.getLastKnownByAuthor(author);
  }
  getByAuthorSince(author: AgentId, since: number): StoredBlob[] {
    return this.inner.getByAuthorSince(author, since);
  }
  getByAuthorBefore(author: AgentId, before: number): StoredBlob[] {
    return this.inner.getByAuthorBefore(author, before);
  }
}
