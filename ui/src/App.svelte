<script lang="ts">
  import Header from "./components/Header.svelte";
  import TableView from "./components/TableView.svelte";
  import HistoryView from "./components/HistoryView.svelte";
  import HouseBot from "./components/HouseBot.svelte";
  import NewTableDialog from "./components/NewTableDialog.svelte";
  import { Table } from "./lib/client.svelte";

  const params = new URLSearchParams(location.search);
  const dev = params.has("dev");

  let table = $state<Table | null>(null);
  let connectError = $state<string | null>(null);
  let houseMode = $state(params.has("house"));
  let dialogOpen = $state(false);
  let nav = $state<"table" | "history">("table");

  let context = $derived(
    !table
      ? undefined
      : houseMode
        ? table.gameCode
          ? `dealing · ${table.gameCode}`
          : "dealing"
        : table.gameCode
          ? `game · ${table.gameCode}`
          : "quick play",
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
  {:else if houseMode}
    <HouseBot {table} onLeave={() => (houseMode = false)} />
  {:else if nav === "history"}
    <HistoryView {table} />
  {:else}
    <TableView {table} onBecomeHouse={() => (houseMode = true)} {dev} />
  {/if}
</main>

{#if dialogOpen && table}
  <NewTableDialog {table} onClose={() => (dialogOpen = false)} />
{/if}
