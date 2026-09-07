/**
 * Hashing, canonical encoding, and Ed25519 signature helpers.
 *
 * Signing keys live inside Peerkit (`IKeyPair.sign`), so this module only needs
 * to produce the exact bytes that get signed and to verify signatures made by
 * other agents. An AgentId is the hex-encoded raw 32-byte Ed25519 public key,
 * which `node:crypto` accepts once wrapped in an SPKI DER header.
 *
 * Lifted from the Battleship-on-Peerkit project unchanged bar this comment —
 * it carries no game logic.
 */

import { createHash, createPublicKey, randomBytes, verify } from "node:crypto";
import type { GameBlob, Unsigned } from "./blob-types.js";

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
  return createHash("sha256").update(input, "utf8").digest("hex");
}

/** SHA-256 of raw bytes. */
export function sha256Bytes(input: Uint8Array): Uint8Array {
  return new Uint8Array(createHash("sha256").update(input).digest());
}

/**
 * A fresh 32-byte hex master salt for a shoe commitment.
 *
 * Every per-card salt in the Merkle commitment (see `deck-commit.ts`) is
 * derived from this one value, so it is the only secret the dealer keeps
 * alongside the shoe order.
 */
export function randomSalt(): string {
  return randomBytes(32).toString("hex");
}

/**
 * The exact bytes covered by a blob's signature: the whole blob minus the
 * signature field itself.
 */
export function signingBytes(blob: Unsigned<GameBlob> | GameBlob): Uint8Array {
  const { signature: _omit, ...rest } = blob as GameBlob;
  return new TextEncoder().encode(canonicalJson(rest));
}

/** DER SPKI header for a raw Ed25519 public key. */
const ED25519_SPKI_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

function publicKeyFromAgentId(agentId: string) {
  if (!/^[0-9a-fA-F]{64}$/.test(agentId)) {
    throw new Error(`AgentId is not a 32-byte hex public key: ${agentId}`);
  }
  const raw = Buffer.from(agentId, "hex");
  return createPublicKey({
    key: Buffer.concat([ED25519_SPKI_PREFIX, raw]),
    format: "der",
    type: "spki",
  });
}

/**
 * Verify that `signature` (hex) over `message` was made by `agentId`.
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
    if (!/^[0-9a-fA-F]{128}$/.test(signature)) return false;
    return verify(
      null,
      message,
      publicKeyFromAgentId(agentId),
      Buffer.from(signature, "hex"),
    );
  } catch {
    return false;
  }
}

/** Verify a blob's own signature against its declared author. */
export function verifyBlobSignature(blob: GameBlob): boolean {
  return verifySignature(blob.agentId, signingBytes(blob), blob.signature);
}
