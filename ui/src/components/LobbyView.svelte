<script lang="ts">
  import { GAMES } from "../lib/matchmaking.mjs";
  import type { Table } from "../lib/client.svelte";

  let {
    table,
    onNew,
    onBecomeHouse,
  }: { table: Table; onNew: () => void; onBecomeHouse: () => void } = $props();
</script>

<div class="empty-hero">
  {#if table.searching}
    <div class="lead">
      {table.searching.code
        ? `Waiting for the ${GAMES[table.game].name} table to open`
        : `Looking for a ${GAMES[table.game].name} table`}
    </div>
    <div class="sub">
      {#if table.searching.code}
        Game code <span class="mono">{table.searching.code}</span>. You'll sit down when the
        dealer opens the table.
      {:else}
        You'll sit down as soon as a dealer has a seat.
      {/if}
    </div>
    <button type="button" onclick={() => table.cancelSearch()}>Cancel</button>
  {:else}
    <div class="lead">Find a table</div>
    <div class="sub">Blackjack, Dragon Tiger or Baccarat. Up to five players against one dealer, at a table nobody else can join.</div>
    <div class="row">
      <button class="primary" type="button" onclick={onNew}>New table</button>
      <button type="button" onclick={onBecomeHouse}>Run the house</button>
    </div>
  {/if}
  {#if table.lastError}
    <div class="sub" style="color:var(--danger)">{table.lastError}</div>
  {/if}
</div>
