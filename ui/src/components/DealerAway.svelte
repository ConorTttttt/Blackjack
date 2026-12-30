<script lang="ts">
  /* Shown at a table whose dealer has stopped answering. */
  import type { Table } from "../lib/client.svelte";

  let { table }: { table: Table } = $props();

  let v = $derived(table.coup ?? table.view);
  let staked = $derived(v?.my_seat != null && v.seats[v.my_seat].bet != null);
  let over = $derived(v?.phase === "settled" || v?.phase === "disputed");
</script>

{#if table.dealerAway && !v?.i_am_dealer}
  <div class="row away" role="status">
    <span class="pill danger">dealer not answering</span>
    <p class="note">
      {#if !staked || over}
        You have nothing at stake, so you can leave.
      {:else if v?.phase === "betting"}
        Your bet only counts once the dealer closes betting. It may still come back.
      {:else}
        If it does not come back in time, you can collect.
      {/if}
    </p>
    {#if !staked || over}
      <button type="button" onclick={() => table.leaveTable()}>Leave table</button>
    {/if}
  </div>
{/if}

<style>
  .away {
    flex-wrap: wrap;
    gap: 0.5rem;
  }
  .note {
    flex: 1;
    margin: 0;
    color: var(--text-dim);
    font-size: 0.9rem;
  }
</style>
