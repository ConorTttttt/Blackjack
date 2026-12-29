<script lang="ts">
  import type { Table } from "../lib/client.svelte";
  import type { DealerStep } from "../lib/types";

  let { table, onLeave }: { table: Table; onLeave?: () => void } = $props();

  let running = $state(true);
  let log = $state<string[]>([]);
  let steps = $state(0);

  function note(s: string) {
    log = [`${new Date().toLocaleTimeString()}  ${s}`, ...log].slice(0, 40);
  }

  function stepLabel(s: DealerStep): string {
    switch (s.step) {
      case "dealt":
        return `dealt card at seq ${s.seq}`;
      default:
        return s.step.replace(/_/g, " ");
    }
  }

  $effect(() => {
    let alive = true;
    (async () => {
      note(`house bot online — round ${table.round}`);
      while (alive) {
        if (running) {
          try {
            // do everything the dealer owes for this round
            for (let i = 0; i < 40; i++) {
              const s = await table.dealerAdvance();
              if (s.step !== "idle" && s.step !== "waiting_on_player") {
                steps += 1;
                note(stepLabel(s));
              }
              if (s.step === "idle" || s.step === "waiting_on_player") break;
            }
            await table.refresh();
            if (table.view?.settled) {
              note(`round ${table.round} settled — next hand`);
              table.nextRound();
            }
          } catch (e) {
            note(`error: ${String((e as Error)?.message ?? e)}`);
          }
        }
        await new Promise((r) => setTimeout(r, 1200));
      }
    })();
    return () => {
      alive = false;
    };
  });
</script>

<div class="panel">
  <div class="row" style="justify-content:space-between">
    <div class="row">
      <span class="dot"></span>
      <strong>House bot</strong>
      <span class="pill accent">round {table.round}</span>
      <span class="pill">{steps} steps</span>
    </div>
    <div class="row">
      <button class="tiny" type="button" onclick={() => (running = !running)}>
        {running ? "Pause" : "Resume"}
      </button>
      {#if onLeave}
        <button class="tiny ghost" type="button" onclick={onLeave}>Play instead</button>
      {/if}
    </div>
  </div>
  <p class="sub" style="color:var(--text-dim)">
    This window is the dealer. It loops <code>dealer_advance</code> for the current
    round and starts the next hand when one settles. Play in another window (drop
    the <code>?house</code>).
  </p>
  <div class="feed">
    {#each log as line (line)}
      <div class="line mono">{line}</div>
    {/each}
  </div>
</div>

<style>
  .feed {
    margin-top: 0.6rem;
    max-height: 320px;
    overflow: auto;
    border-top: 1px solid var(--border);
    padding-top: 0.5rem;
  }
  .line {
    font-size: 0.8rem;
    color: var(--text-dim);
    padding: 0.15rem 0;
  }
</style>
