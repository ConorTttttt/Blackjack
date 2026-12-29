<script lang="ts">
  import Identicon from "./Identicon.svelte";
  import { shortHash, copy } from "../lib/hash";

  let {
    pubkey,
    self = false,
    label,
    size = 20,
  }: { pubkey: string; self?: boolean; label?: string; size?: number } = $props();

  let text = $derived(label ?? (self ? "you" : shortHash(pubkey, 6)));
  let copied = $state(false);

  async function onClick() {
    if (await copy(pubkey)) {
      copied = true;
      setTimeout(() => (copied = false), 1200);
    }
  }
</script>

<button class="agent" onclick={onClick} title="Copy agent key">
  <Identicon seed={pubkey || "unknown"} {size} />
  <span class="lbl mono">{copied ? "copied" : text}</span>
</button>

<style>
  .agent {
    all: unset;
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    padding: 0.15rem 0.4rem;
    border-radius: var(--radius-pill);
    cursor: pointer;
    color: var(--text-dim);
  }
  .agent:hover {
    background: var(--panel-2);
    color: var(--text);
  }
  .lbl {
    font-size: 0.8rem;
  }
</style>
