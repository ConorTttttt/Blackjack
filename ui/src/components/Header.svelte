<script lang="ts">
  import Chip from "./Chip.svelte";
  import AgentBadge from "./AgentBadge.svelte";
  import { party } from "../lib/party.svelte";
  import { theme } from "../lib/theme.svelte";
  import { GAMES } from "../lib/matchmaking.mjs";
  import type { Table } from "../lib/client.svelte";

  let {
    table,
    context,
    view = "table",
    onNav,
    onNew,
  }: {
    table: Table | null;
    context?: string;
    view?: "table" | "history";
    onNav?: (v: "table" | "history") => void;
    onNew?: () => void;
  } = $props();

  let peerLabel = $derived(
    table?.peers == null ? "syncing…" : `${table.peers} ${table.peers === 1 ? "peer" : "peers"}`,
  );
  let syncing = $derived(table?.peers == null || table.peers === 0);
  let balance = $derived(table?.history?.balance ?? null);
</script>

<header class="app-header">
  <div class="zone left">
    <span class="dot" class:offline={!table}></span>
    <strong>{table?.cell ? GAMES[table.game].name : "Card Games"}</strong>
    {#if context}<span class="pill accent">{context}</span>{/if}
  </div>

  <div class="zone center">
    <nav class="nav">
      <button class:active={view === "table"} type="button" onclick={() => onNav?.("table")}>
        Table
      </button>
      <button class:active={view === "history"} type="button" onclick={() => onNav?.("history")}>
        History
      </button>
    </nav>
  </div>

  <div class="zone right">
    {#if balance != null}
      <span class="chip credits" title="Derived credits — see History">
        <Chip value={25} size="1.1rem" bare /> {balance.toLocaleString()}
      </span>
    {/if}
    {#if table?.online !== false}
      <span class="peer" class:syncing>
        <span class="dot"></span>
        <span class="mono peer-lbl">{peerLabel}</span>
      </span>
    {/if}
    <button class="ghost" type="button" onclick={() => theme.toggle()} title="Toggle theme">
      {theme.current === "dark" ? "☀" : "☾"}
    </button>
    {#if table?.myPubKeyB64}
      <AgentBadge
        pubkey={table.myPubKeyB64}
        self
        label={party.here ? party.nameOf(table.myPubKeyB64, () => "you") : undefined}
      />
    {/if}
    <!-- structural, not the screen's primary action -->
    <button class="new" type="button" aria-label="New table" onclick={onNew} disabled={!table}>
      +<span class="wide">&nbsp;New table</span>
    </button>
  </div>
</header>

<style>
  .left .dot.offline {
    background: var(--text-faint);
    box-shadow: none;
  }
  .peer {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    color: var(--text-dim);
  }
  .peer-lbl {
    font-size: 0.78rem;
  }
  .credits {
    cursor: default;
    color: var(--accent-2);
    font-family: var(--sans);
    font-weight: 700;
    font-variant-numeric: tabular-nums;
  }
  strong {
    font-family: var(--display);
    font-size: 1.3rem;
    font-weight: 700;
    white-space: nowrap;
  }
  .new {
    white-space: nowrap;
  }
  @media (max-width: 760px) {
    .left .pill,
    .peer-lbl,
    .wide,
    .right :global(.peer),
    .right :global(.agent .lbl) {
      display: none;
    }
  }
</style>
