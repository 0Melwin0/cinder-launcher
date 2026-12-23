<script lang="ts">
  import ProgressBar from "../components/ProgressBar.svelte";
  import Icon from "../components/Icon.svelte";
  import { api } from "../lib/api";
  import { app, go, kickTasks } from "../lib/store.svelte";
  import { bytes, speed } from "../lib/format";

  $effect(() => kickTasks());

  const active = $derived(app.tasks.filter((t) => t.state === "running"));
  const failed = $derived(app.tasks.filter((t) => t.state === "failed"));
  const done = $derived(app.tasks.filter((t) => t.state === "done"));
  const totalSpeed = $derived(active.reduce((s, t) => s + t.speed_bps, 0));
  const overall = $derived.by(() => {
    const total = active.reduce((s, t) => s + t.total_files, 0);
    return total ? active.reduce((s, t) => s + t.finished_files, 0) / total : 0;
  });
  const remaining = $derived(active.reduce((s, t) => s + (t.total_files - t.finished_files), 0));

  async function clear() {
    await api.clearFinishedTasks();
    kickTasks();
  }
</script>

<div class="page">
  <div class="head">
    <h1>Downloads</h1>
    {#if done.length || failed.length}<button class="ghost" onclick={clear}>Clear finished</button>{/if}
  </div>

  <section class="summary card">
    <div><span class="muted">Speed</span><b>{active.length ? speed(totalSpeed) || "0 B/s" : "Idle"}</b></div>
    <div><span class="muted">Active tasks</span><b>{active.length}</b></div>
    <div><span class="muted">Files waiting</span><b>{remaining}</b></div>
    <div class="grow"><span class="muted">Overall</span><ProgressBar value={active.length ? overall : 0} /></div>
  </section>

  {#snippet row(t: (typeof app.tasks)[number])}
    <div class="task card">
      <div class="icon {t.state}"><Icon name={t.state === "running" ? "download" : t.state === "done" ? "check" : "alert"} size={18} /></div>
      <div class="body">
        <div class="top">
          <b>{t.title}</b>
          <span class="muted small">
            {#if t.state === "running"}
              {t.finished_files} / {t.total_files} files · {bytes(t.bytes)}{t.expected_bytes ? ` of ~${bytes(t.expected_bytes)}` : ""} · {speed(t.speed_bps) || (t.finished_files < t.total_files ? "waiting…" : "installing…")}
            {:else if t.state === "done"}
              {t.downloaded_files ? `${t.downloaded_files} downloaded, ${t.total_files - t.downloaded_files} already up to date` : `${t.total_files} files verified`} · {(t.elapsed_ms / 1000).toFixed(1)} s
            {:else}
              Failed after {(t.elapsed_ms / 1000).toFixed(1)} s
            {/if}
          </span>
        </div>
        {#if t.state !== "done"}<ProgressBar value={t.total_files ? t.finished_files / t.total_files : 0} state={t.state} />{/if}
        {#if t.error}<div class="err small">{t.error}</div>{/if}
      </div>
      {#if t.instance_id}<button class="ghost sm" onclick={() => go({ name: "instance", id: t.instance_id! })}>Open</button>{/if}
    </div>
  {/snippet}

  {#if active.length}<h2>Active</h2>{#each active as t (t.id)}{@render row(t)}{/each}{/if}
  {#if failed.length}<h2>Failed</h2>{#each failed as t (t.id)}{@render row(t)}{/each}{/if}
  {#if done.length}<h2>Completed</h2>{#each done as t (t.id)}{@render row(t)}{/each}{/if}
  {#if !app.tasks.length}
    <div class="empty muted"><Icon name="download" size={36} /><p>No downloads yet. Game files, libraries and Java runtimes appear here while they download.</p></div>
  {/if}
</div>

<style>
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  h1 {
    font-size: 22px;
    margin: 0;
  }
  h2 {
    font-size: 13px;
    color: var(--text-dim);
    text-transform: uppercase;
    letter-spacing: 0.06em;
    margin: 22px 0 8px;
  }
  .summary {
    display: flex;
    gap: 28px;
    align-items: center;
    padding: 16px 20px;
    margin-top: 16px;
  }
  .summary > div {
    display: flex;
    flex-direction: column;
    gap: 6px;
    font-size: 12px;
  }
  .summary b {
    font-size: 18px;
  }
  .grow {
    flex: 1;
  }
  .task {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 16px;
    margin-bottom: 8px;
  }
  .icon {
    width: 36px;
    height: 36px;
    border-radius: var(--radius-sm);
    display: grid;
    place-items: center;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .icon.done {
    background: var(--surface-3);
    color: var(--text-dim);
  }
  .icon.failed {
    background: rgba(239, 68, 68, 0.12);
    color: var(--danger);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .top {
    display: flex;
    justify-content: space-between;
    gap: 12px;
  }
  .small {
    font-size: 12px;
  }
  .err {
    color: #fca5a5;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 80px 0;
    text-align: center;
  }
</style>
