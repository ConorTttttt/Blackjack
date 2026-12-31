<script lang="ts">
  import Header from "./components/Header.svelte";
  import CoupTable from "./components/CoupTable.svelte";
  import PokerTable from "./components/PokerTable.svelte";
  import RouletteTable from "./components/RouletteTable.svelte";
  import SicBoTable from "./components/SicBoTable.svelte";
  import TableView from "./components/TableView.svelte";
  import HistoryView from "./components/HistoryView.svelte";
  import HoldemTable from "./components/HoldemTable.svelte";
  import HouseBot from "./components/HouseBot.svelte";
  import LobbyView from "./components/LobbyView.svelte";
  import NewTableDialog from "./components/NewTableDialog.svelte";
  import { Table } from "./lib/client.svelte";
  import type { HouseGame } from "./lib/types";

  const params = new URLSearchParams(location.search);

  let table = $state<Table | null>(null);
  let connectError = $state<string | null>(null);
  let dealing = $state(params.has("house"));
  /** the private game being dealt, if any; otherwise the house is public */
  let game = $state<HouseGame | null>(null);
  let dialogOpen = $state(false);
  let nav = $state<"table" | "history">("table");

  let context = $derived(
    !table ? undefined : dealing ? "dealing" : table.cell ? "at the table" : "lobby",
  );

  $effect(() => {
    Table.connect()
      .then((t) => (table = t))
      .catch((e) => (connectError = String(e?.message ?? e)));
  });
</script>

<Header
  {table}
  {context}
  view={nav}
  onNav={(v) => {
    nav = v;
    if (v === "history") table?.refreshHistory();
  }}
  onNew={() => (dialogOpen = true)}
/>

<main class="workspace">
  {#if connectError}
    <div class="empty-hero">
      <div class="lead">Not connected to a conductor</div>
      <div class="sub">
        Run the UI inside <code>hc-spin</code> (or the packaged desktop app). Dev loop:
        <code>cd ui && nix develop ../holochain -c npm run app</code> with
        <code>npm run dev</code> in another terminal.
      </div>
      <div class="sub mono" style="color:var(--danger)">{connectError}</div>
    </div>
  {:else if !table}
    <div class="panel"><div class="skeleton" style="height:260px"></div></div>
  {:else if dealing}
    <HouseBot
      {table}
      {game}
      onLeave={() => {
        dealing = false;
        game = null;
      }}
    />
  {:else if nav === "history"}
    <HistoryView {table} />
  {:else if table.cell && table.game !== "blackjack"}
    {#if table.game === "roulette"}
      <RouletteTable {table} />
    {:else if table.game === "sic_bo"}
      <SicBoTable {table} />
    {:else if table.game === "three_card_poker"}
      <PokerTable {table} />
    {:else if table.game === "holdem"}
      <HoldemTable {table} />
    {:else}
      <CoupTable {table} game={table.game} />
    {/if}
  {:else if table.cell}
    <TableView {table} />
  {:else}
    <LobbyView
      {table}
      onNew={() => (dialogOpen = true)}
      onBecomeHouse={() => (dealing = true)}
    />
  {/if}
</main>

{#if dialogOpen && table}
  <NewTableDialog
    {table}
    onDeal={(g) => {
      game = g;
      dealing = true;
    }}
    onClose={() => (dialogOpen = false)}
  />
{/if}
