<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type Backup, type World } from "../lib/api";
  import { toast } from "../lib/store.svelte";
  import { bytes } from "../lib/format";

  let { id, running }: { id: string; running: boolean } = $props();

  let worlds = $state<World[] | null>(null);
  let backups = $state<Backup[]>([]);
  let error = $state<string | null>(null);
  let busy = $state(new Set<string>());
  let open = $state<World | null>(null);
  let confirm = $state<{ kind: "restore"; b: Backup } | { kind: "delete"; w: World } | null>(null);

  async function load() {
    try {
      [worlds, backups] = await Promise.all([api.worlds(id), api.worldBackups(id, null)]);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }
  $effect(() => {
    void id;
    load();
  });

  const backupsOf = (w: string) => backups.filter((b) => b.world === w);
  const mode = (w: World) => (w.hardcore ? "Hardcore" : w.game_mode ? w.game_mode[0].toUpperCase() + w.game_mode.slice(1) : "");
  const when = (ms: number | null) => (ms ? new Date(ms).toLocaleString() : "never");

  async function backup(w: World) {
    busy = new Set(busy).add(w.folder);
    try {
      const b = await api.worldBackup(id, w.folder);
      toast(`Backed up ${w.name} (${bytes(b.size)}).`);
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy.delete(w.folder);
      busy = new Set(busy);
    }
  }

  async function doConfirm() {
    if (!confirm) return;
    const c = confirm;
    confirm = null;
    try {
      if (c.kind === "restore") {
        const safety = await api.worldRestore(id, c.b.world, c.b.file);
        toast(safety ? `Restored. The world as it was is kept as a backup too.` : `Restored ${c.b.world}.`);
      } else {
        await api.worldDelete(id, c.w.folder);
        toast(`${c.w.name} moved to the launcher's trash folder.`);
        open = null;
      }
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  async function removeBackup(b: Backup) {
    try {
      await api.worldBackupDelete(id, b.world, b.file);
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
</script>

<div class="bar">
  <span class="muted small">{worlds ? `${worlds.length} world${worlds.length === 1 ? "" : "s"}` : ""}</span>
  <div class="row">
    <button onclick={load}><Icon name="refresh" size={15} /> Refresh</button>
    <button onclick={() => api.worldOpenFolder(id, null, true)}><Icon name="folder" size={15} /> Backups folder</button>
    <button onclick={() => api.worldOpenFolder(id, null)}><Icon name="folder" size={15} /> Saves folder</button>
  </div>
</div>

{#if error}
  <p class="error">{error}</p>
{:else if !worlds}
  <p class="muted"><Icon name="spinner" size={16} /> Loading…</p>
{:else if !worlds.length}
  <div class="card empty"><Icon name="globe" size={30} /><p class="muted">No worlds yet. Worlds you create in the game show up here.</p></div>
{:else}
  <div class="list">
    {#each worlds as w (w.folder)}
      <div class="card world">
        {#if w.icon}<img src={convertFileSrc(w.icon)} alt="" />{:else}<div class="noicon"><Icon name="globe" size={24} /></div>{/if}
        <button class="info" onclick={() => (open = w)}>
          <b>{w.name}</b>
          <span class="muted small">
            {#if w.damaged}<span class="error">Couldn't read level.dat</span> · {/if}{mode(w)}{w.cheats ? " · cheats" : ""}{w.version ? ` · ${w.version}` : ""} · {bytes(w.size)}
          </span>
          <span class="muted small">Last played {when(w.last_played)} · {backupsOf(w.folder).length} backup{backupsOf(w.folder).length === 1 ? "" : "s"}</span>
        </button>
        <button onclick={() => backup(w)} disabled={busy.has(w.folder)} title={running ? "The game is running; the backup may miss the last few seconds" : ""}>
          {#if busy.has(w.folder)}<Icon name="spinner" size={15} />{:else}<Icon name="archive" size={15} />{/if} Back up
        </button>
      </div>
    {/each}
  </div>
{/if}

{#snippet worldDetail(w: World)}
  <Modal title={w.name} width={600} onclose={() => (open = null)}>
    <div class="detail">
      <p class="muted small mono">saves/{w.folder}</p>
      <div class="row">
        <button onclick={() => backup(w)} disabled={busy.has(w.folder)}><Icon name="archive" size={15} /> Back up now</button>
        <button onclick={() => api.worldOpenFolder(id, w.folder)}><Icon name="folder" size={15} /> Open folder</button>
        <button class="danger-ghost" disabled={running} onclick={() => (confirm = { kind: "delete", w })}><Icon name="trash" size={15} /> Delete</button>
      </div>
      <h3>Backups</h3>
      {#each backupsOf(w.folder) as b (b.file)}
        <div class="backup">
          <div>
            <b>{new Date(b.created * 1000).toLocaleString()}</b>
            <span class="muted small">{bytes(b.size)}</span>
          </div>
          <div class="row">
            <button disabled={running} onclick={() => (confirm = { kind: "restore", b })}><Icon name="refresh" size={14} /> Restore</button>
            <button class="ghost icon" onclick={() => removeBackup(b)} aria-label="Delete backup"><Icon name="trash" size={14} /></button>
          </div>
        </div>
      {:else}
        <p class="muted">No backups yet.</p>
      {/each}
      {#if running}<p class="muted small">Close the game to restore or delete worlds.</p>{/if}
    </div>
  </Modal>
{/snippet}

{#if open}
  {@render worldDetail(open)}
{/if}

{#if confirm}
  <Modal title={confirm.kind === "restore" ? "Restore backup?" : "Delete world?"} width={460} onclose={() => (confirm = null)}>
    {#if confirm.kind === "restore"}
      <p>
        <b>{confirm.b.world}</b> goes back to how it was on {new Date(confirm.b.created * 1000).toLocaleString()}. The world as it is now is backed
        up first, so you can undo this.
      </p>
    {:else}
      <p><b>{confirm.w.name}</b> is moved to the launcher's trash folder. You can get it back from there.</p>
    {/if}
    <div class="row end">
      <button onclick={() => (confirm = null)}>Cancel</button>
      <button class={confirm.kind === "delete" ? "danger" : "primary"} onclick={doConfirm}>{confirm.kind === "restore" ? "Restore" : "Delete"}</button>
    </div>
  </Modal>
{/if}

<style>
  .bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 12px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .world {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
  }
  .world img,
  .noicon {
    width: 48px;
    height: 48px;
    border-radius: var(--radius-sm);
    image-rendering: pixelated;
    flex: none;
  }
  .noicon {
    display: grid;
    place-items: center;
    background: var(--surface-2, rgba(255, 255, 255, 0.05));
  }
  .info {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 2px;
    background: none;
    border: none;
    padding: 0;
    text-align: left;
    cursor: pointer;
    color: inherit;
  }
  .detail {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .detail h3 {
    margin: 6px 0 0;
  }
  .backup {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 8px 0;
    border-top: 1px solid var(--border, rgba(255, 255, 255, 0.08));
  }
  .backup > div:first-child {
    display: flex;
    flex-direction: column;
  }
  .end {
    justify-content: flex-end;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 30px;
  }
</style>
