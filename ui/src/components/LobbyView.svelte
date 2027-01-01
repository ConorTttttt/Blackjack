<script lang="ts">
  import Die from "./Die.svelte";
  import PlayingCard from "./PlayingCard.svelte";
  import Wheel from "./Wheel.svelte";
  import { GAMES } from "../lib/matchmaking.mjs";
  import { copy } from "../lib/hash";
  import { party } from "../lib/party.svelte";
  import type { Table } from "../lib/client.svelte";
  import type { Card, GameId } from "../lib/types";

  let {
    table,
    onNew,
    onBecomeHouse,
  }: { table: Table; onNew: () => void; onBecomeHouse: () => void } = $props();

  // Suits are clubs, diamonds, hearts, spades; ranks count from the ace at 0.
  const tiles: { game: GameId; line: string; cards?: Card[] }[] = [
    {
      game: "blackjack",
      line: "Get closer to 21 than the dealer",
      cards: [{ rank: 0, suit: 3 }, { rank: 10, suit: 2 }],
    },
    {
      game: "dragon_tiger",
      line: "One card each, high card wins",
      cards: [{ rank: 12, suit: 0 }, { rank: 6, suit: 1 }],
    },
    {
      game: "baccarat",
      line: "Back the hand closest to 9",
      cards: [{ rank: 8, suit: 2 }, { rank: 11, suit: 3 }],
    },
    {
      game: "andar_bahar",
      line: "Which side matches the joker first?",
      cards: [{ rank: 9, suit: 0 }, { rank: 9, suit: 2 }],
    },
    { game: "roulette", line: "One ball, 37 pockets, bets all over" },
    { game: "sic_bo", line: "Call what three dice will show" },
    {
      game: "three_card_poker",
      line: "Three cards: play them or fold",
      cards: [{ rank: 9, suit: 3 }, { rank: 10, suit: 3 }, { rank: 11, suit: 3 }],
    },
    {
      game: "holdem",
      line: "Against each other, with no dealer to trust",
      cards: [{ rank: 0, suit: 2 }, { rank: 12, suit: 2 }],
    },
  ];
  let hosting = $derived(table.searching?.hosting);
  let asked = $derived(table.searching?.asked);
  let copied = $state(false);

  /** In a party: who has a table open for this game. */
  function openBy(game: GameId): string | null {
    const offer = table.offers.find((o) => o.game === game);
    return offer ? party.nameOf(offer.by) : null;
  }

  async function copyLink(code: string) {
    if (await copy(table.shareLink(code))) {
      copied = true;
      setTimeout(() => (copied = false), 1200);
    }
  }

  function choose(game: GameId) {
    table.game = game; // the dialog starts from it
    onNew();
  }
</script>

<div class="empty-hero">
  {#if table.searching}
    <div class="lead">
      {asked
        ? `At ${party.nameOf(asked)}'s ${GAMES[table.game].name} table`
        : hosting
        ? `Waiting for players: ${hosting.waiting + 1} of ${hosting.size} here`
        : table.searching.code
        ? `Waiting for the ${GAMES[table.game].name} table to open`
        : `Looking for a ${GAMES[table.game].name} table`}
    </div>
    <div class="sub">
      {#if asked}
        {party.nameOf(asked)} starts when everybody is there.
      {:else if hosting && party.here}
        Your party sees that you have a table open. Nobody can join after you start.
      {:else if party.here}
        Nobody is dealing yet. One of you has to: that player picks {GAMES[table.game].name} and
        then "Deal for the party".
      {:else if hosting && table.searching.code}
        Send them this code. The table opens by itself when everyone is in, and nobody can
        join after that.
        <div class="code">{table.searching.code}</div>
      {:else if GAMES[table.game].peers && !table.searching.code}
        You'll sit down as soon as somebody else wants to play.
      {:else if table.searching.code}
        Game code <span class="mono">{table.searching.code}</span>. You'll sit down when the
        dealer opens the table.
      {:else}
        You'll sit down as soon as a dealer has a seat.
      {/if}
    </div>
    <div class="row">
      {#if hosting && !asked && (table.searching.code || party.here)}
        {@const code = table.searching.code}
        {#if code}
          <button type="button" onclick={() => copyLink(code)}>
            {copied ? "Copied" : "Copy invite link"}
          </button>
        {/if}
        <button
          class="primary"
          type="button"
          disabled={hosting.waiting === 0 || table.startNow}
          onclick={() => (table.startNow = true)}
        >
          Start now
        </button>
      {/if}
      <button type="button" onclick={() => table.cancelSearch()}>Cancel</button>
    </div>
  {:else}
    <h1>Pick a table</h1>
    <div class="sub">
      {#if table.online}
        Your own table, which nobody else can join once play starts. Or practise alone, against a
        computer dealer.
      {:else}
        You are not connected to other players, so here you practise alone, against a computer dealer.
      {/if}
    </div>
    <div class="tiles">
      {#each tiles.filter((t) => table.online || !GAMES[t.game].peers) as t (t.game)}
        {@const host = openBy(t.game)}
        <button class="tile" type="button" data-felt={t.game} onclick={() => choose(t.game)}>
          <span class="fan" aria-hidden="true">
            {#if t.cards}
              {#each t.cards as card, i (i)}
                <PlayingCard {card} rot={(i - (t.cards.length - 1) / 2) * 14} />
              {/each}
            {:else if t.game === "sic_bo"}
              <span class="dice">{#each [2, 5, 6] as d (d)}<Die value={d} size="3.6rem" />{/each}</span>
            {:else}
              <Wheel size="7.9rem" />
            {/if}
          </span>
          <strong>{GAMES[t.game].name}</strong>
          <span class="line">{t.line}</span>
          {#if host}
            <span class="pill ok">{host} {GAMES[t.game].peers ? "wants to play" : "is dealing"}</span>
          {/if}
        </button>
      {/each}
    </div>
    {#if table.online && !party.here}<button type="button" onclick={onBecomeHouse}>Run the house</button>{/if}
  {/if}
  {#if table.lastError}
    <div class="sub" style="color:var(--danger)">{table.lastError}</div>
  {/if}
</div>

<style>
  h1 {
    margin: 0;
    font-size: clamp(2.2rem, 6vw, 3.4rem);
    line-height: 1.1;
  }
  .tiles {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 1.2rem;
    width: 100%;
    margin: 1.4rem 0;
  }
  .tile {
    flex: 0 1 21rem;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.3rem;
    padding: 1.6rem 1rem 1.3rem;
    border: 0.5rem solid #47271a;
    border-radius: 1.2rem;
    background: radial-gradient(90% 90% at 50% 25%, var(--felt), var(--felt-deep));
    box-shadow:
      var(--shadow),
      inset 0 3px 12px rgba(0, 0, 0, 0.5);
    transition: transform var(--t-enter);
  }
  .tile:hover {
    background: radial-gradient(100% 100% at 50% 25%, var(--felt), var(--felt-deep));
    transform: translateY(-4px);
  }
  .fan {
    display: flex;
    margin-bottom: 0.9rem;
  }
  .dice {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    height: 7.9rem;
  }
  .tile strong {
    color: var(--ink);
    font-family: var(--display);
    font-size: 1.8rem;
    line-height: 1.2;
  }
  .code {
    margin-top: 0.6rem;
    color: var(--accent-2);
    font-family: var(--mono);
    font-size: 1.5rem;
    font-weight: 800;
    letter-spacing: 0.1em;
  }
  .line {
    color: var(--text-dim);
    font-weight: 500;
  }
</style>
