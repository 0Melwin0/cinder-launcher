<script lang="ts">
  import Icon from "./Icon.svelte";
  import { gameState, play, stopGame } from "../lib/store.svelte";

  let { id, name, compact = false }: { id: string; name: string; compact?: boolean } = $props();
  const st = $derived(gameState(id));

  function onclick(e: MouseEvent) {
    e.stopPropagation();
    if (st === "running") stopGame(id);
    else if (st === "idle") play({ id, name });
  }
</script>

<button {onclick} disabled={st === "preparing"} title={st === "running" ? "Stop" : "Play"} class={["play", st, { compact: compact }]}>
  {#if st === "preparing"}
    <Icon name="spinner" size={compact ? 16 : 18} />{#if !compact}<span>Starting</span>{/if}
  {:else if st === "running"}
    <Icon name="stop" size={compact ? 14 : 16} fill />{#if !compact}<span>Stop</span>{/if}
  {:else}
    <Icon name="play" size={compact ? 14 : 16} fill />{#if !compact}<span>Play</span>{/if}
  {/if}
</button>

<style>
  .play {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    border: 0;
    border-radius: var(--radius-sm);
    padding: 9px 18px;
    font-weight: 650;
    color: var(--accent-ink);
    background: var(--accent);
    box-shadow: 0 4px 16px var(--accent-glow);
    transition: transform 0.12s, filter 0.12s, background 0.2s;
  }
  .play:hover:not(:disabled) {
    filter: brightness(1.08);
    transform: translateY(-1px);
  }
  .play:active:not(:disabled) {
    transform: translateY(0);
  }
  .play.running {
    background: var(--danger);
    color: white;
    box-shadow: 0 4px 16px rgba(239, 68, 68, 0.3);
  }
  .play.preparing {
    background: var(--surface-3);
    color: var(--text);
    box-shadow: none;
  }
  .compact {
    padding: 0;
    width: 36px;
    height: 36px;
    justify-content: center;
    border-radius: 50%;
  }
</style>
