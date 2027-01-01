<script lang="ts">
  // A new Cinder: what changed, and installing it.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText } from "../lib/api";
  import { bytes } from "../lib/format";
  import { app } from "../lib/store.svelte";

  let busy = $state(false);
  let error = $state<string | null>(null);
  let progress = $state<{ bytes: number; total: number | null } | null>(null);
  const percent = $derived(progress?.total ? Math.min(100, (progress.bytes / progress.total) * 100) : 0);
  const done = $derived(!!progress?.total && progress.bytes >= progress.total);

  onMount(() => {
    const un = listen<{ bytes: number; total: number | null }>("update-progress", (e) => (progress = e.payload));
    return () => un.then((f) => f());
  });

  async function install() {
    busy = true;
    error = null;
    try {
      await api.updateInstall();
    } catch (e) {
      error = errorText(e);
      busy = false;
      progress = null;
    }
  }
  const close = () => {
    if (!busy) app.updateOpen = false;
  };
</script>

<Modal title="Cinder {app.update?.version} is available" width={520} onclose={close}>
  <div class="col">
    <p class="muted small">You have {app.info?.version}. Your instances, worlds and settings stay as they are.</p>
    {#if app.update?.notes}<div class="notes">{app.update.notes}</div>{/if}
    {#if busy}
      <div class="bar"><div style="width:{percent}%"></div></div>
      <p class="muted small">{done ? "Installing. Cinder closes and opens again by itself." : progress ? `Downloading ${bytes(progress.bytes)}${progress.total ? ` of ${bytes(progress.total)}` : ""}` : "Starting the download…"}</p>
    {/if}
    {#if error}<p class="error">{error}</p>{/if}
    <div class="row">
      <button disabled={busy} onclick={close}>Later</button>
      <button class="primary" disabled={busy} onclick={install}><Icon name={busy ? "spinner" : "download"} size={15} /> Update and restart</button>
    </div>
  </div>
</Modal>

<style>
  .col {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  p {
    margin: 0;
  }
  .notes {
    max-height: 280px;
    overflow: auto;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-0);
    white-space: pre-wrap;
    line-height: 1.5;
    user-select: text;
  }
  .bar {
    height: 6px;
    border-radius: 999px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .bar div {
    height: 100%;
    background: var(--accent);
    transition: width 0.15s;
  }
  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
