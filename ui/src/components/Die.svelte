<script lang="ts">
  let { value, size = "1.4rem" }: { value: number; size?: string } = $props();

  // Pips on a 3 by 3 grid, counted along the rows.
  const PIPS = [[], [4], [0, 8], [0, 4, 8], [0, 2, 6, 8], [0, 2, 4, 6, 8], [0, 2, 3, 5, 6, 8]];
</script>

<svg viewBox="0 0 40 40" style:width={size} style:height={size} aria-hidden="true">
  <rect x="1" y="1" width="38" height="38" rx="8" />
  {#each PIPS[value] as p (p)}
    <circle
      class:ace={value === 1 || value === 4}
      cx={10 + (p % 3) * 10}
      cy={10 + Math.floor(p / 3) * 10}
      r={value === 1 ? 6 : 4}
    />
  {/each}
</svg>

<style>
  svg {
    flex: none;
    filter: drop-shadow(0 2px 2px rgba(0, 0, 0, 0.4));
  }
  rect {
    fill: #fffdf7;
    stroke: #cfc3ab;
  }
  circle {
    fill: #1a1618;
  }
  /* as on the dice this game is played with */
  .ace {
    fill: #c0202f;
  }
</style>
