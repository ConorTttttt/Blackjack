/**
 * Browser stub for `node:net`. Only `isIP` is imported (by peerkit's relay
 * address helpers), and only on the relay/Node path — never reached here.
 */
export function isIP(_input: string): number {
  return 0;
}
export default { isIP };
