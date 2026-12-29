<script lang="ts">
  import { copy } from "../lib/hash";
  import type { Table } from "../lib/client.svelte";

  let {
    table,
    onClose,
  }: { table: Table; onClose: () => void } = $props();

  let el: HTMLDialogElement;
  let busy = $state(false);
  let err = $state<string | null>(null);
  let joinCode = $state("");
  let created = $state<string | null>(null);
  let copied = $state(false);

  $effect(() => {
    el.showModal();
  });

  async function guard(fn: () => Promise<void>) {
    if (busy) return;
    busy = true;
    err = null;
    try {
      await fn();
    } catch (e) {
      err = String((e as Error)?.message ?? e).replace(/Guest\("([^"]+)"\)/, "$1");
    } finally {
      busy = false;
    }
  }

  const playHouse = () =>
    guard(async () => {
      (window as unknown as { house?: { start: () => void } }).house?.start();
      table.nextRound();
      el.close();
    });

  const createGame = () =>
    guard(async () => {
      created = await table.newGame();
    });

  const join = () =>
    guard(async () => {
      await table.joinGame(joinCode);
      el.close();
    });

  async function copyLink() {
    if (await copy(table.shareLink())) {
      copied = true;
      setTimeout(() => (copied = false), 1200);
    }
  }
</script>

<dialog bind:this={el} onclose={onClose}>
  <div class="dialog-head">
    <div>
      <h3>New table</h3>
      <span class="field-label">Quick play against the house, or a private game with a friend.</span>
    </div>
    <button class="ghost" type="button" onclick={() => el.close()}>Close ✕</button>
  </div>

  {#if created}
    <div class="panel share">
      <span class="field-label">Private game created — share this:</span>
      <div class="code">{created}</div>
      <div class="row">
        <button class="chip" type="button" onclick={copyLink}>
          {copied ? "copied" : "copy invite link ⧉"}
        </button>
      </div>
      <p class="sub">
        Your friend opens the link (or enters the code). You're both alone on this
        table's network. One of you deals ("Deal from this window"), the other
        plays. Cross-machine also needs a shared bootstrap/signal server.
      </p>
      <button class="primary" type="button" onclick={() => el.close()}>Done</button>
    </div>
  {:else}
    <div class="choices">
      <button class="card choice" type="button" onclick={playHouse} disabled={busy}>
        <strong>Play the house</strong>
        <span class="sub">The shared quick-play table with a computer dealer.</span>
      </button>

      <button class="card choice" type="button" onclick={createGame} disabled={busy}>
        <strong>Create a private game</strong>
        <span class="sub">Its own network. You get a code to share with one friend.</span>
      </button>

      <div class="card choice join">
        <strong>Join with a code</strong>
        <div class="row">
          <input
            placeholder="ABCD2345EFGH"
            bind:value={joinCode}
            oninput={() => (joinCode = joinCode.toUpperCase())}
            maxlength="12"
          />
          <button class="primary" type="button" onclick={join} disabled={busy || !joinCode.trim()}>
            Join
          </button>
        </div>
      </div>
    </div>
  {/if}

  {#if err}<p class="sub" style="color:var(--danger)">{err}</p>{/if}
</dialog>

<style>
  .choices {
    display: grid;
    gap: 0.6rem;
  }
  .choice {
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 0.35rem;
  }
  .choice.join {
    cursor: default;
  }
  .choice .sub {
    color: var(--text-dim);
    font-size: 0.85rem;
  }
  .share {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    align-items: flex-start;
  }
  .code {
    font-family: var(--mono);
    font-size: 1.5rem;
    font-weight: 800;
    letter-spacing: 0.1em;
    color: var(--accent-2);
  }
  input {
    text-transform: uppercase;
    letter-spacing: 0.1em;
  }
</style>
