<script lang="ts">
  import Icon from "./Icon.svelte";
  import { api, errorText } from "../lib/api";
  import { app, kickTasks, serverPhase, toast } from "../lib/store.svelte";

  let { id, compact = false }: { id: string; compact?: boolean } = $props();
  const phase = $derived(serverPhase(id));

  async function onclick(e: MouseEvent) {
    e.stopPropagation();
    try {
      if (phase === "running" || phase === "starting") await api.host.stop(id);
      else if (!phase) {
        kickTasks();
        await api.host.start(id);
      }
    } catch (err) {
      // A failed start also arrives as an event, which shows its own message.
      if (!app.serverStates[id]?.error) toast(errorText(err), "error", 8000);
    }
  }
  const label = { preparing: "Preparing", starting: "Stop", running: "Stop", stopping: "Stopping" };
</script>

<button {onclick} disabled={phase === "preparing" || phase === "stopping"} class={["go", { stop: phase === "running" || phase === "starting", compact }]} aria-label={phase ? label[phase] : "Start"}>
  {#if phase === "preparing" || phase === "stopping"}<Icon name="spinner" size={16} />
  {:else if phase}<Icon name="stop" size={15} fill />
  {:else}<Icon name="play" size={15} fill />{/if}
  {#if !compact}<span>{phase ? label[phase] : "Start"}</span>{/if}
</button>

<style>
  .go {
    border: 0;
    font-weight: 650;
    padding: 9px 18px;
    color: var(--accent-ink);
    background: var(--accent);
  }
  .go:hover:not(:disabled) {
    background: var(--accent);
    filter: brightness(1.08);
  }
  .go.stop {
    background: var(--danger);
    color: white;
  }
  .go:disabled {
    background: var(--surface-3);
    color: var(--text);
    opacity: 1;
  }
  .compact {
    padding: 0;
    width: 36px;
    height: 36px;
    justify-content: center;
    border-radius: 50%;
  }
</style>
