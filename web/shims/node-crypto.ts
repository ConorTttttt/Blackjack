/**
 * Browser stub for `node:crypto`. Peerkit's certificate helper imports
 * `webcrypto`; it is only used when minting a relay's WebRTC-Direct cert, which
 * the browser never does. Point it at the platform WebCrypto so the name
 * resolves and stays usable if anything else reaches for it.
 */
export const webcrypto = globalThis.crypto;
export default { webcrypto };
