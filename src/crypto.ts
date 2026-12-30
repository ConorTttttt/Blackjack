/**
 * Hashing, canonical encoding, and Ed25519 signature helpers.
 *
 * Signing keys live inside Peerkit (`IKeyPair.sign`), so this module only needs
 * to produce the exact bytes that get signed and to verify signatures made by
 * other agents. An AgentId is the hex-encoded raw 32-byte Ed25519 public key —
 * exactly what `@noble/ed25519` verifies against, no SPKI wrapping needed.
 *
 * Lifted from the Battleship-on-Peerkit project and retargeted onto `@noble`
 * (the same primitives Peerkit itself signs with) so it runs unchanged in Node
 * and in the browser — it carries no game logic.
 */

import * as ed25519 from "@noble/ed25519";
import { sha256 as nobleSha256, sha512 } from "@noble/hashes/sha2.js";
import { bytesToHex, hexToBytes, randomBytes } from "@noble/hashes/utils.js";
import type { GameBlob, Unsigned } from "./blob-types.js";

// Enable @noble/ed25519's synchronous API (mirrors Peerkit's own setup).
ed25519.hashes.sha512 = sha512;

/**
 * Deterministic JSON: object keys sorted, `undefined` members dropped.
 *
 * Both peers must derive byte-identical input for a hash or signature, and
 * `JSON.stringify` does not guarantee key order across construction sites.
 */
export function canonicalJson(value: unknown): string {
  if (value === undefined) return "null";
  if (value === null || typeof value !== "object") {
    return JSON.stringify(value) ?? "null";
  }
  if (Array.isArray(value)) {
    return `[${value.map(canonicalJson).join(",")}]`;
  }
  const obj = value as Record<string, unknown>;
  const keys = Object.keys(obj)
    .filter((k) => obj[k] !== undefined)
    .sort();
  return `{${keys
    .map((k) => `${JSON.stringify(k)}:${canonicalJson(obj[k])}`)
    .join(",")}}`;
}

/** SHA-256 of a UTF-8 string, hex-encoded. */
export function sha256(input: string): string {
  return bytesToHex(nobleSha256(new TextEncoder().encode(input)));
}

/** SHA-256 of raw bytes. */
export function sha256Bytes(input: Uint8Array): Uint8Array {
  return nobleSha256(input);
}

/**
 * A fresh 32-byte hex master salt for a shoe commitment.
 *
 * Every per-card salt in the Merkle commitment (see `deck-commit.ts`) is
 * derived from this one value, so it is the only secret the dealer keeps
 * alongside the shoe order.
 */
export function randomSalt(): string {
  return bytesToHex(randomBytes(32));
}

/** A uniform random integer in `0..max-1`, from the system's secure source. */
export function randomInt(max: number): number {
  // Discard the uneven tail, so every value is exactly as likely.
  const limit = Math.floor(0x1_0000_0000 / max) * max;
  for (;;) {
    const n = new DataView(randomBytes(4).buffer).getUint32(0);
    if (n < limit) return n % max;
  }
}

/**
 * The exact bytes covered by a blob's signature: the whole blob minus the
 * signature field itself.
 */
export function signingBytes(blob: Unsigned<GameBlob> | GameBlob): Uint8Array {
  const { signature: _omit, ...rest } = blob as GameBlob;
  return new TextEncoder().encode(canonicalJson(rest));
}

/**
 * Verify that `signature` (hex) over `message` was made by `agentId` (the
 * hex-encoded raw 32-byte Ed25519 public key).
 *
 * Returns false rather than throwing on malformed input: these values come
 * from the network and a bad blob must not take the process down.
 */
export function verifySignature(
  agentId: string,
  message: Uint8Array,
  signature: string,
): boolean {
  try {
    if (!/^[0-9a-fA-F]{64}$/.test(agentId)) return false;
    if (!/^[0-9a-fA-F]{128}$/.test(signature)) return false;
    return ed25519.verify(hexToBytes(signature), message, hexToBytes(agentId));
  } catch {
    return false;
  }
}

/** Verdicts by blob object: blobs are never changed once decoded. */
const verdicts = new WeakMap<GameBlob, boolean>();

/** Verify a blob's own signature against its declared author. */
export function verifyBlobSignature(blob: GameBlob): boolean {
  let ok = verdicts.get(blob);
  if (ok === undefined) {
    ok = verifySignature(blob.agentId, signingBytes(blob), blob.signature);
    verdicts.set(blob, ok);
  }
  return ok;
}
