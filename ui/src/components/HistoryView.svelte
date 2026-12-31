<script lang="ts">
  import type { Table } from "../lib/client.svelte";
  import { COUP_OUTCOME_TEXT, OUTCOME_TEXT, sideText, winnerText, type RoundSummary, type Side, type Stake } from "../lib/types";

  let { table }: { table: Table } = $props();
  let h = $derived(table.history);
  let net = $derived(h ? h.balance - h.starting_chips : 0);

  const fmt = (n: number) => n.toLocaleString();
  const outcome = (r: RoundSummary) =>
    r.outcome
      ? { ...OUTCOME_TEXT, ...COUP_OUTCOME_TEXT }[r.outcome]
      : r.outcome === null || !r.delta
        ? "Sat out"
        : r.delta > 0
          ? "Won"
          : "Lost";
  const spots = (s: Stake[]) =>
    s.length > 4 ? `${s.length} spots` : s.map((x) => sideText(x.on)).join(", ");
  const wager = (r: RoundSummary) =>
    r.bet == null ? (r.bet === null ? "—" : "") : `bet ${fmt(r.bet)}${r.stakes ? ` on ${spots(r.stakes)}` : ""}`;
  const cameUp = (w: Side) =>
    typeof w === "object" && "roll" in w ? `rolled ${sideText(w)}` : `${winnerText(w)} won`;
  const when = (ms: number) =>
    ms > 0 ? new Date(ms).toLocaleString([], { dateStyle: "short", timeStyle: "short" }) : "—";
</script>

<div class="panel head">
  <div class="bal">
    <span class="field-label">Credits</span>
    <span class="big" class:up={net > 0} class:down={net < 0}>{h ? fmt(h.balance) : "…"}</span>
  </div>
  <div class="meta">
    <span>starting stack {h ? fmt(h.starting_chips) : "1,000"}</span>
    <span class="net" class:up={net > 0} class:down={net < 0}>
      {net >= 0 ? "+" : ""}{fmt(net)} net
    </span>
  </div>
  <p class="disclaimer">
    Points from your settled hands at this table. Each new table starts a fresh
    stack. An enforced,
    transferable balance is the casino ledger (not built yet).
  </p>
</div>

<div class="panel list">
  {#if !h}
    <div class="skeleton" style="height:180px"></div>
  {:else if h.rounds.length === 0}
    <div class="empty">No rounds played yet.</div>
  {:else}
    {#each [...h.rounds].reverse() as hand (hand.round)}
      <div class="hrow">
        <span class="rnd mono">#{hand.round}</span>
        <span class="bet">{wager(hand)}{hand.winner ? ` · ${cameUp(hand.winner)}` : ""}</span>
        {#if hand.disputed}
          <span class="pill danger">dispute</span>
        {:else if hand.settled}
          <span
            class="pill"
            class:ok={(hand.delta ?? 0) > 0}
            class:danger={(hand.delta ?? 0) < 0}
          >
            {outcome(hand)}
          </span>
        {:else}
          <span class="pill warn">in progress</span>
        {/if}
        <span
          class="delta mono"
          class:up={(hand.delta ?? 0) > 0}
          class:down={(hand.delta ?? 0) < 0}
        >
          {hand.delta == null ? "" : `${hand.delta >= 0 ? "+" : ""}${fmt(hand.delta)}`}
        </span>
        <span class="at">{when(hand.at)}</span>
      </div>
    {/each}
  {/if}
</div>

<style>
  .head {
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
    margin-bottom: 1rem;
  }
  .bal {
    display: flex;
    flex-direction: column;
  }
  .big {
    font-size: 2rem;
    font-weight: 800;
    font-variant-numeric: tabular-nums;
    letter-spacing: -0.02em;
  }
  .up {
    color: var(--ok);
  }
  .down {
    color: var(--danger);
  }
  .meta {
    display: flex;
    gap: 1rem;
    color: var(--text-dim);
    font-size: 0.85rem;
  }
  .net {
    font-weight: 600;
  }
  .disclaimer {
    margin: 0.4rem 0 0;
    color: var(--text-faint);
    font-size: 0.8rem;
    max-width: 60ch;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
  }
  .hrow {
    display: grid;
    grid-template-columns: 3rem 1fr auto 5rem auto;
    align-items: center;
    gap: 0.6rem;
    padding: 0.5rem 0.6rem;
    border-radius: var(--radius-sm);
    background: var(--panel-2);
    font-size: 0.88rem;
  }
  .rnd {
    color: var(--text-faint);
  }
  .bet {
    color: var(--text-dim);
  }
  .delta {
    font-weight: 700;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }
  .at {
    color: var(--text-faint);
    font-size: 0.8rem;
    white-space: nowrap;
  }
  .pill {
    justify-self: start;
  }
  @media (max-width: 640px) {
    .hrow {
      grid-template-columns: 2.5rem 1fr auto auto;
    }
    .hrow .bet,
    .hrow .at {
      display: none;
    }
  }
</style>
