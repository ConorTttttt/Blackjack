<script lang="ts">
  /* One casino chip, in the usual colour for its value. */
  let {
    value,
    size = "3.4rem",
    bare = false,
    text = String(value),
  }: { value: number; size?: string; bare?: boolean; text?: string } = $props();
  const COLORS: Record<number, string> = {
    1: "#8b8378",
    5: "#b3202e",
    10: "#1f55a3",
    25: "#17764a",
    50: "#c2570c",
    100: "#1d1a1c",
  };
</script>

<span class="disc" style="--c:{COLORS[value] ?? COLORS[1]};--s:{size}" aria-hidden="true">
  {#if !bare}{text}{/if}
</span>

<style>
  .disc {
    --edge: #f6ecd6;
    display: inline-grid;
    place-items: center;
    flex: 0 0 auto;
    width: var(--s);
    height: var(--s);
    border-radius: 50%;
    background:
      radial-gradient(
        circle closest-side,
        var(--c) 0 58%,
        var(--edge) 59% 63%,
        var(--c) 64% 69%,
        transparent 70%
      ),
      repeating-conic-gradient(from -12deg, var(--edge) 0 24deg, var(--c) 24.5deg 59.5deg);
    box-shadow:
      0 2px 4px rgba(0, 0, 0, 0.5),
      inset 0 0 0 1px rgba(0, 0, 0, 0.35),
      inset 0 2px 3px rgba(255, 255, 255, 0.25);
    color: #fff;
    font-family: var(--sans);
    font-weight: 800;
    font-size: calc(var(--s) * 0.27);
    line-height: 1;
    font-variant-numeric: tabular-nums;
  }
</style>
