/*
 * identicon.ts — dependency-free deterministic agent avatars (brief §5.1).
 * A mirrored 5×5 blockie: 3 left columns decided from a byte-seeded PRNG,
 * mirrored to the right; foreground hue from one byte. Returns an <svg> string.
 */

/** xmur3 + sfc32: a tiny deterministic PRNG seeded from arbitrary bytes. */
function rng(bytes: Uint8Array): () => number {
  let h = 1779033703 ^ bytes.length;
  for (let i = 0; i < bytes.length; i++) {
    h = Math.imul(h ^ bytes[i], 3432918353);
    h = (h << 13) | (h >>> 19);
  }
  let a = h >>> 0;
  let b = Math.imul(h ^ 0x9e3779b9, 2654435761) >>> 0;
  let c = Math.imul(h ^ 0x85ebca6b, 2246822519) >>> 0;
  let d = Math.imul(h ^ 0xc2b2ae35, 3266489917) >>> 0;
  return () => {
    a |= 0;
    b |= 0;
    c |= 0;
    d |= 0;
    const t = (((a + b) | 0) + d) | 0;
    d = (d + 1) | 0;
    a = b ^ (b >>> 9);
    b = (c + (c << 3)) | 0;
    c = (c << 21) | (c >>> 11);
    c = (c + t) | 0;
    return (t >>> 0) / 4294967296;
  };
}

const GRID = 5;

/**
 * A deterministic identicon for `key` (raw bytes or a base64/hex-ish string).
 * `size` is the pixel edge; the SVG scales cleanly.
 */
export function identiconSvg(key: Uint8Array | string, size = 28): string {
  const bytes =
    typeof key === "string" ? new TextEncoder().encode(key) : key;
  const next = rng(bytes.length ? bytes : new Uint8Array([0]));

  const hue = Math.floor(next() * 360);
  const fg = `hsl(${hue} 62% 62%)`;
  const bg = `hsl(${hue} 24% 18%)`;

  const cell = 100 / GRID;
  let rects = "";
  for (let x = 0; x < Math.ceil(GRID / 2); x++) {
    for (let y = 0; y < GRID; y++) {
      if (next() > 0.55) {
        const mx = GRID - 1 - x;
        rects += `<rect x="${x * cell}" y="${y * cell}" width="${cell}" height="${cell}"/>`;
        if (mx !== x) {
          rects += `<rect x="${mx * cell}" y="${y * cell}" width="${cell}" height="${cell}"/>`;
        }
      }
    }
  }

  return (
    `<svg width="${size}" height="${size}" viewBox="0 0 100 100" ` +
    `xmlns="http://www.w3.org/2000/svg" aria-hidden="true" ` +
    `style="border-radius:5px;display:block">` +
    `<rect width="100" height="100" fill="${bg}"/>` +
    `<g fill="${fg}">${rects}</g>` +
    `</svg>`
  );
}
