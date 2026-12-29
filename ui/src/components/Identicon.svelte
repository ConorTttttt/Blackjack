<script lang="ts">
  import { identiconSvg } from "../lib/identicon";

  let { seed, size = 28 }: { seed: string; size?: number } = $props();
  let svg = $derived(identiconSvg(seed, size));
</script>

<!-- aria-hidden; the adjacent text label is the accessible name (brief §7) -->
<span class="identicon" style="width:{size}px;height:{size}px">{@html svg}</span>

<style>
  .identicon {
    display: inline-flex;
    flex: 0 0 auto;
  }
</style>
