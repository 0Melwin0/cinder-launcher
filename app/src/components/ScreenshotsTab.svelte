<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import Icon from "./Icon.svelte";
  import { api, errorText, type Screenshot } from "../lib/api";
  import { toast } from "../lib/store.svelte";

  let { id }: { id: string } = $props();

  let shots = $state<Screenshot[] | null>(null);
  let error = $state<string | null>(null);
  let viewing = $state<number | null>(null);
  // Load thumbnails a page at a time: folders with thousands of screenshots are common.
  let shown = $state(60);

  async function load() {
    try {
      shots = await api.screenshots(id);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }
  $effect(() => {
    void id;
    load();
  });

  async function remove(s: Screenshot) {
    try {
      await api.screenshotDelete(id, s.file);
      viewing = null;
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (viewing === null || !shots) return;
    if (e.key === "ArrowRight") viewing = Math.min(shots.length - 1, viewing + 1);
    else if (e.key === "ArrowLeft") viewing = Math.max(0, viewing - 1);
    else if (e.key === "Escape") viewing = null;
  }
</script>

<svelte:window {onkeydown} />

<div class="bar">
  <span class="muted small">{shots ? `${shots.length} screenshot${shots.length === 1 ? "" : "s"} · F2 in game takes one` : ""}</span>
  <div class="row">
    <button onclick={load}><Icon name="refresh" size={15} /> Refresh</button>
    <button onclick={() => api.screenshotOpen(id, null)}><Icon name="folder" size={15} /> Open folder</button>
  </div>
</div>

{#if error}
  <p class="error">{error}</p>
{:else if !shots}
  <p class="muted"><Icon name="spinner" size={16} /> Loading…</p>
{:else if !shots.length}
  <div class="card empty"><Icon name="image" size={30} /><p class="muted">No screenshots yet.</p></div>
{:else}
  <div class="grid">
    {#each shots.slice(0, shown) as s, i (s.file)}
      <button class="thumb" onclick={() => (viewing = i)} title={s.file}>
        <img src={convertFileSrc(s.path)} alt={s.file} loading="lazy" decoding="async" />
      </button>
    {/each}
  </div>
  {#if shots.length > shown}
    <div class="center"><button onclick={() => (shown += 60)}>Show more ({shots.length - shown} left)</button></div>
  {/if}
{/if}

{#snippet viewer(s: Screenshot, count: number)}
  <div class="viewer" role="presentation" onclick={() => (viewing = null)}>
    <img src={convertFileSrc(s.path)} alt={s.file} />
    <!-- svelte-ignore a11y_click_events_have_key_events (keys are handled on the window) -->
    <div class="vbar" role="toolbar" tabindex="-1" onclick={(e) => e.stopPropagation()}>
      <span>{s.file} · {new Date(s.taken * 1000).toLocaleString()}</span>
      <button class="ghost icon" disabled={viewing === 0} onclick={() => (viewing = (viewing ?? 1) - 1)} aria-label="Previous"><Icon name="back" size={16} /></button>
      <button class="ghost icon flip" disabled={viewing === count - 1} onclick={() => (viewing = (viewing ?? 0) + 1)} aria-label="Next"><Icon name="back" size={16} /></button>
      <button class="ghost" onclick={() => api.screenshotOpen(id, s.file)}><Icon name="external" size={15} /> Open</button>
      <button class="ghost" onclick={() => api.screenshotOpen(id, s.file, true)}><Icon name="folder" size={15} /> Show in folder</button>
      <button class="ghost" onclick={() => remove(s)}><Icon name="trash" size={15} /> Delete</button>
      <button class="ghost icon" onclick={() => (viewing = null)} aria-label="Close"><Icon name="x" size={16} /></button>
    </div>
  </div>
{/snippet}

{#if viewing !== null && shots?.[viewing]}
  {@render viewer(shots[viewing], shots.length)}
{/if}

<style>
  .bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 12px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(200px, 1fr));
    gap: 10px;
  }
  .thumb {
    padding: 0;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    overflow: hidden;
    aspect-ratio: 16 / 9;
    background: var(--surface-2);
    cursor: zoom-in;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
  }
  .viewer {
    position: fixed;
    inset: 0;
    z-index: 50;
    background: rgba(0, 0, 0, 0.88);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 12px;
    padding: 24px;
  }
  .viewer img {
    max-width: 100%;
    max-height: calc(100% - 60px);
    object-fit: contain;
  }
  .vbar {
    display: flex;
    align-items: center;
    gap: 6px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 6px 10px;
  }
  .vbar span {
    margin-right: 8px;
    font-size: 13px;
  }
  .flip :global(svg) {
    transform: scaleX(-1);
  }
  .center {
    display: flex;
    justify-content: center;
    margin-top: 12px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 30px;
  }
</style>
