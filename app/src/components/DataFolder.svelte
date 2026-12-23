<script lang="ts">
  // Settings card: where Cinder keeps its data, and moving it elsewhere.
  import { onMount } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type DataFolderCheck, type DataFolderStatus, type DataMove } from "../lib/api";
  import { bytes } from "../lib/format";
  import { toast } from "../lib/store.svelte";

  let status = $state<DataFolderStatus | null>(null);
  let checking = $state(false);
  let check = $state<DataFolderCheck | null>(null);
  let moving = $state(false);
  let progress = $state<DataMove | null>(null);
  let error = $state<string | null>(null);
  let confirmDelete = $state(false);
  let deleting = $state(false);

  const tooBig = $derived(!!check && check.kind === "new" && check.free !== null && check.free < check.bytes);
  const percent = $derived(progress?.total ? Math.min(100, (progress.bytes / progress.total) * 100) : 0);

  async function refresh() {
    try {
      status = await api.dataFolderStatus();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  onMount(() => {
    refresh();
    const un = listen<DataMove>("data-move", (e) => (progress = e.payload));
    return () => un.then((f) => f());
  });

  async function pick() {
    const path = await open({ directory: true, title: "Choose where Cinder keeps its data" });
    if (typeof path === "string") await look(path);
  }
  async function look(path: string) {
    checking = true;
    error = null;
    try {
      check = await api.dataFolderCheck(path);
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      checking = false;
    }
  }
  async function change() {
    if (!check) return;
    moving = true;
    progress = null;
    error = null;
    try {
      // Cinder restarts when this is done, so the dialog stays until then.
      await api.dataFolderChange(check.path, check.kind === "existing");
    } catch (e) {
      error = errorText(e);
      moving = false;
    }
  }
  async function deleteOld() {
    deleting = true;
    try {
      await api.dataFolderDeleteOld();
      toast("Old copy deleted.", "success");
      confirmDelete = false;
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      deleting = false;
      refresh();
    }
  }
</script>

<section class="card pad">
  <h3>Data folder</h3>
  <p class="muted small">Your instances, worlds, accounts list and downloaded game files are kept here.</p>
  <span class="mono path">{status?.path}</span>
  <div class="row-start">
    <button class="sm" onclick={() => api.openDataFolder()}><Icon name="folder" size={13} /> Open</button>
    {#if status?.default_path}
      <button class="sm" disabled={checking} onclick={pick}><Icon name={checking ? "spinner" : "download"} size={13} /> Change…</button>
      {#if !status.is_default}<button class="ghost sm" disabled={checking} onclick={() => look(status!.default_path!)}>Back to default</button>{/if}
    {/if}
  </div>
  {#if status && !status.default_path}<p class="muted small">Set by the LAUNCHER_DATA_DIR environment variable, so it can't be changed here.</p>{/if}
  {#if status?.previous}
    <div class="old">
      <div>
        <b>Old copy from your last move</b>
        <span class="mono path">{status.previous}</span>
      </div>
      <button class="sm danger-ghost" onclick={() => (confirmDelete = true)}><Icon name="trash" size={13} /> Delete old copy</button>
    </div>
  {/if}
</section>

{#if check}
  <Modal title={moving ? "Moving your data" : check.kind === "new" ? "Move your data here?" : "Use this data folder?"} onclose={() => !moving && (check = null)} width={480}>
    <span class="mono path">{check.path}</span>
    {#if moving}
      <div class="bar" role="progressbar" aria-valuenow={Math.round(percent)} aria-valuemin="0" aria-valuemax="100"><span style="width:{percent}%"></span></div>
      <p class="muted small">
        {progress?.total ? `${bytes(progress.bytes)} of ${bytes(progress.total)}, ${progress.files} of ${progress.total_files} files. ` : "Getting ready. "}
        Cinder restarts by itself when it's done. Don't close it.
      </p>
    {:else}
      {#if check.kind === "new"}
        <p>
          Cinder copies {bytes(check.bytes)} ({check.files} files) here, then restarts. Your current folder is kept as a backup until
          you delete it in Settings.
        </p>
        {#if check.free !== null}<p class="muted small">{bytes(check.free)} free on that drive.</p>{/if}
        {#if tooBig}<p class="err">There isn't enough free space on that drive.</p>{/if}
      {:else}
        <p>
          This folder already has Cinder data, so Cinder will restart and use it as it is. Nothing is copied: your current instances
          and accounts stay in the current folder, and you can switch back to it later.
        </p>
      {/if}
      {#if error}<p class="err">{error} Nothing was changed.</p>{/if}
      <div class="modal-actions">
        <button class="ghost" onclick={() => (check = null)}>Cancel</button>
        <button class="primary" disabled={tooBig} onclick={change}>{check.kind === "new" ? "Move and restart" : "Use it and restart"}</button>
      </div>
    {/if}
  </Modal>
{/if}

{#if confirmDelete && status?.previous}
  <Modal title="Delete the old copy?" onclose={() => !deleting && (confirmDelete = false)} width={460}>
    <span class="mono path">{status.previous}</span>
    <p>Everything Cinder kept there is permanently deleted. Check first that your instances and worlds show up properly in the new folder. This can't be undone.</p>
    <div class="modal-actions">
      <button class="ghost" disabled={deleting} onclick={() => (confirmDelete = false)}>Cancel</button>
      <button class="danger" disabled={deleting} onclick={deleteOld}>{#if deleting}<Icon name="spinner" size={14} />{/if} Delete permanently</button>
    </div>
  </Modal>
{/if}

<style>
  .pad {
    padding: 16px 18px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 14px;
  }
  .pad > p {
    margin: 0 0 6px;
  }
  .path {
    display: block;
    overflow-wrap: anywhere;
    font-size: 12px;
    color: var(--text-dim);
  }
  .row-start {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
  .old {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-top: 14px;
    padding-top: 14px;
    border-top: 1px solid var(--border);
  }
  .old button {
    flex-shrink: 0;
  }
  .bar {
    height: 8px;
    margin: 16px 0 10px;
    border-radius: 4px;
    background: var(--surface-3);
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--accent);
    transition: width 0.15s linear;
  }
  .modal-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 16px;
  }
  .err {
    color: var(--danger);
  }
</style>
