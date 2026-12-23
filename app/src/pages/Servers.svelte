<script lang="ts">
  import Icon from "../components/Icon.svelte";
  import InstanceIcon from "../components/InstanceIcon.svelte";
  import NewServerDialog from "../components/NewServerDialog.svelte";
  import ServerButton from "../components/ServerButton.svelte";
  import { app, go } from "../lib/store.svelte";
  import { loaderName, relativeTime } from "../lib/format";

  let creating = $state(false);
  const text = { preparing: "Getting files", starting: "Starting", running: "Online", stopping: "Stopping" };
</script>

<div class="page">
  <header>
    <div>
      <h1>Servers</h1>
      <p class="muted">Run Minecraft servers on this computer, each with its own mods and world.</p>
    </div>
    <button class="primary" onclick={() => (creating = true)}><Icon name="plus" size={16} /> New server</button>
  </header>

  {#if app.servers.length}
    <div class="list">
      {#each app.servers as s (s.id)}
        {@render row(s)}
      {/each}
    </div>
  {:else}
    <div class="card empty">
      <Icon name="server" size={34} />
      <b>No servers yet</b>
      <p class="muted">Start from scratch, or make one from an instance: Cinder copies its mods and leaves out the ones that only work on players' computers.</p>
      <button class="primary" onclick={() => (creating = true)}><Icon name="plus" size={16} /> New server</button>
    </div>
  {/if}
</div>

{#snippet row(s: (typeof app.servers)[number])}
  <div class="card row">
    <button class="open" onclick={() => go({ name: "server", id: s.id })}>
      <InstanceIcon id={s.id} name={s.name} icon={s.icon} size={52} />
      <span class="info">
        <b>{s.name}</b>
        <span class="muted small">Minecraft {s.game_version} · {loaderName[s.loader] ?? s.loader}{s.mod_count ? ` · ${s.mod_count} mods` : ""} · port {s.port}</span>
      </span>
      {#if app.serverStates[s.id]?.phase}
        <span class={["state", app.serverStates[s.id].phase]}><i></i>{text[app.serverStates[s.id].phase!]}{app.serverStates[s.id].phase === "running" ? ` · ${app.serverStates[s.id].players.length} playing` : ""}</span>
      {:else}
        <span class="state muted">Last run {relativeTime(s.last_played).toLowerCase()}</span>
      {/if}
    </button>
    <ServerButton id={s.id} />
  </div>
{/snippet}

{#if creating}<NewServerDialog onclose={() => (creating = false)} />{/if}

<style>
  header {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    gap: 16px;
    margin-bottom: 18px;
  }
  h1 {
    margin: 0 0 4px;
    font-size: 26px;
  }
  header p {
    margin: 0;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 16px 12px 12px;
  }
  .open {
    all: unset;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 14px;
    flex: 1;
    min-width: 0;
    border-radius: var(--radius-sm);
  }
  .open:focus-visible {
    outline: 2px solid var(--accent);
  }
  .info {
    display: flex;
    flex-direction: column;
    gap: 2px;
    flex: 1;
    min-width: 0;
  }
  .small {
    font-size: 12px;
  }
  .state {
    display: inline-flex;
    align-items: center;
    gap: 7px;
    font-size: 13px;
    white-space: nowrap;
  }
  .state i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: #f5a524;
  }
  .state.running i {
    background: #34c77b;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 48px 24px;
    text-align: center;
  }
  .empty p {
    margin: 0 0 8px;
    max-width: 460px;
    line-height: 1.5;
  }
</style>
