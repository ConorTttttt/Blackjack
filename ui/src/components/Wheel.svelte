<script lang="ts">
  /* A single-zero wheel. Give it a pocket and the ball runs round to it. */
  import { pocketColor } from "../lib/types";

  let {
    pocket = null,
    ms = 0,
    size = "15rem",
  }: { pocket?: number | null; /** how long the ball runs */ ms?: number; size?: string } = $props();

  /** Clockwise from the top. */
  const ORDER = [
    0, 32, 15, 19, 4, 21, 2, 25, 17, 34, 6, 27, 13, 36, 11, 30, 8, 23, 10, 5, 24, 16, 33, 1, 20,
    14, 31, 9, 22, 18, 29, 7, 28, 12, 35, 3, 26,
  ];
  const STEP = 360 / ORDER.length;
  const FILL = { green: "#1b8a4f", red: "#b3202e", black: "#191517" };
  const at = (r: number, deg: number) => {
    const a = ((deg - 90) * Math.PI) / 180;
    return `${(r * Math.cos(a)).toFixed(2)} ${(r * Math.sin(a)).toFixed(2)}`;
  };
  const sector = `M ${at(94, -STEP / 2)} A 94 94 0 0 1 ${at(94, STEP / 2)} L ${at(54, STEP / 2)} A 54 54 0 0 0 ${at(54, -STEP / 2)} Z`;

  let angle = $derived(pocket == null ? 0 : 5 * 360 + ORDER.indexOf(pocket) * STEP);
</script>

<svg
  viewBox="-108 -108 216 216"
  style="width:{size};--ms:{ms}ms;--angle:{angle}deg"
  role="img"
  aria-label={pocket == null ? "Roulette wheel" : "Roulette wheel, ball in play"}
>
  <circle r="107" fill="#2c150d" />
  <circle r="104" fill="#6b3d28" />
  <circle r="96" fill="#d9b562" />
  {#each ORDER as n, i (n)}
    <g transform="rotate({i * STEP})">
      <path d={sector} fill={FILL[pocketColor(n)]} stroke="#d9b562" stroke-width="0.7" />
      <text y="-82" text-anchor="middle">{n}</text>
    </g>
  {/each}
  <circle r="54" fill="#4a2618" stroke="#d9b562" stroke-width="1.5" />
  <circle r="40" fill="#6b3d28" />
  {#each [0, 45, 90, 135] as a (a)}
    <line y1="-34" y2="34" transform="rotate({a})" stroke="#d9b562" stroke-width="2.5" />
  {/each}
  <circle r="11" fill="#ecd08a" stroke="#8a6420" />
  {#if pocket != null}
    <g class="orbit"><circle class="ball" cy="-64" r="5" /></g>
  {/if}
</svg>

<style>
  svg {
    display: block;
    max-width: 100%;
    filter: drop-shadow(0 8px 14px rgba(0, 0, 0, 0.45));
  }
  text {
    fill: #fff;
    font-family: var(--sans);
    font-size: 9px;
    font-weight: 700;
  }
  .orbit {
    transform: rotate(var(--angle));
    animation: orbit var(--ms) cubic-bezier(0.15, 0.6, 0.25, 1);
  }
  .ball {
    fill: #fffdf5;
    stroke: rgba(0, 0, 0, 0.5);
    /* rides the rim, then drops in */
    animation: drop var(--ms) ease-in;
  }
  @keyframes orbit {
    from {
      transform: rotate(0deg);
    }
  }
  @keyframes drop {
    from,
    60% {
      transform: translateY(-36px);
    }
  }
</style>
