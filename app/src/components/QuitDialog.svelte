<script lang="ts">
  // Closing Cinder while servers run: they'd be left with nobody at the console.
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText } from "../lib/api";
  import { app, toast } from "../lib/store.svelte";

  let busy = $state(false);
  const up = $derived(app.servers.filter((s) => app.serverStates[s.id]?.phase));
  const players = $derived(up.reduce((n, s) => n + (app.serverStates[s.id]?.players.length ?? 0), 0));

  async function quit() {
    busy = true;
    try {
      await api.host.stopAllAndQuit();
    } catch (e) {
      toast(errorText(e), "error", 9000);
      busy = false;
    }
  }
</script>

<Modal title={up.length === 1 ? "A server is running" : "Servers are running"} width={460} onclose={() => (app.quitOpen = false)}>
  <p>
    <b>{up.map((s) => s.name).join(", ") || "A server"}</b>
    {up.length === 1 ? "has" : "have"} to stop before Cinder can close. {up.length === 1 ? "Its world is" : "Their worlds are"} saved first.
    {#if players}<br />{players} player{players === 1 ? "" : "s"} will be disconnected.{/if}
  </p>
  <div class="row">
    <button onclick={() => (app.quitOpen = false)}>Keep Cinder open</button>
    <button class="danger" disabled={busy} onclick={quit}>{#if busy}<Icon name="spinner" size={15} /> Saving and stopping…{:else}Stop and quit{/if}</button>
  </div>
</Modal>

<style>
  p {
    margin: 0 0 18px;
    line-height: 1.5;
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
