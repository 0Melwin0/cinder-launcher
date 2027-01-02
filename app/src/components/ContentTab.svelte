<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import ContentIcon from "./ContentIcon.svelte";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import Suggestions from "./Suggestions.svelte";
  import { api, errorText, type ContentKind, type ContentUpdate, type InstalledItem } from "../lib/api";
  import { go, toast } from "../lib/store.svelte";
  import { bytes } from "../lib/format";

  let { id, name, vanilla, server = false }: { id: string; name: string; vanilla: boolean; server?: boolean } = $props();

  const all: [ContentKind, string][] = [
    ["mod", "Mods"],
    ["resourcepack", "Resource packs"],
    ["shaderpack", "Shader packs"],
  ];

  // Resource packs and shaders are up to each player.
  const groups = $derived(server ? all.slice(0, 1) : all);

  let items = $state<InstalledItem[] | null>(null);
  let error = $state<string | null>(null);
  let filter = $state("");
  let updates = $state<ContentUpdate[] | null>(null);
  let checking = $state(false);
  let updating = $state(false);
  let detail = $state<InstalledItem | null>(null);
  const site = (i: InstalledItem) => (i.source ? (i.source.provider === "modrinth" ? "Modrinth" : "CurseForge") : "Local file");
  let opening = $state(false);
  async function openPage(i: InstalledItem) {
    if (!i.source) return;
    opening = true;
    try {
      const page =
        i.source.provider === "curseforge"
          ? `https://www.curseforge.com/projects/${i.source.project_id}`
          : (await api.contentProject(i.source.provider, i.source.project_id)).page_url;
      await api.openUrl(page);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      opening = false;
    }
  }

  async function load() {
    try {
      items = await api.contentList(id);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }
  $effect(() => {
    void id;
    updates = null;
    load();
    const un = listen<string>("content-changed", (e) => {
      if (e.payload === id) load();
    });
    return () => {
      un.then((f) => f());
    };
  });

  const shown = $derived(
    (items ?? []).filter((i) => !filter || i.title.toLowerCase().includes(filter.toLowerCase()) || i.filename.toLowerCase().includes(filter.toLowerCase())),
  );
  const updateFor = $derived(new Map((updates ?? []).map((u) => [`${u.kind}/${u.filename}`, u])));

  async function toggle(i: InstalledItem) {
    try {
      await api.contentSetEnabled(id, i.kind, i.filename, !i.enabled);
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  async function remove(i: InstalledItem) {
    try {
      await api.contentRemove(id, i.kind, i.filename);
      toast(`Removed ${i.title}.`);
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  async function checkUpdates() {
    checking = true;
    try {
      updates = await api.contentUpdates(id);
      if (!updates.length) toast("Everything is up to date.", "success");
      await load(); // hand-added files may have been identified
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      checking = false;
    }
  }
  async function applyUpdates(only?: ContentUpdate) {
    if (!updates?.length) return;
    updating = true;
    try {
      const names = (only ? [only] : updates).map((u) => u.filename);
      const done = await api.contentApplyUpdates(id, names);
      updates = updates.filter((u) => !names.includes(u.filename));
      toast(`Updated ${done.length} item${done.length === 1 ? "" : "s"}.`, "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      updating = false;
    }
  }
  async function addFiles(kind: ContentKind) {
    const picked = await open({ multiple: true, filters: [{ name: kind === "mod" ? "Mods" : "Packs", extensions: kind === "mod" ? ["jar"] : ["zip"] }] });
    if (!picked) return;
    try {
      const n = await api.contentAddFiles(id, kind, Array.isArray(picked) ? picked : [picked]);
      toast(`Added ${n} file${n === 1 ? "" : "s"}.`, "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    }
  }
</script>

<div class="bar">
  <div class="search">
    <Icon name="search" size={15} />
    <input placeholder="Filter installed content" bind:value={filter} />
  </div>
  <button class="primary" onclick={() => go({ name: "discover", instanceId: id })}><Icon name="compass" size={16} /> Browse content</button>
  <button onclick={checkUpdates} disabled={checking || !items?.length}>
    <Icon name={checking ? "spinner" : "download"} size={16} /> Check for updates
  </button>
  {#if updates?.length}
    <button class="primary" onclick={() => applyUpdates()} disabled={updating}>
      {#if updating}<Icon name="spinner" size={16} />{/if} Update all ({updates.length})
    </button>
  {/if}
</div>

{#if error}
  <p class="error">{error}</p>
{:else if !items}
  <p class="muted"><Icon name="spinner" size={16} /> Reading files…</p>
{:else}
  {#each groups as [kind, label]}
    <section>
      <header>
        <h3>{label} <span class="muted">{items.filter((i) => i.kind === kind).length}</span></h3>
        <div class="row">
          <button class="ghost sm" onclick={() => addFiles(kind)} disabled={kind === "mod" && vanilla}><Icon name="plus" size={14} /> Add files</button>
          <button class="ghost sm" onclick={() => api.openContentFolder(id, kind)}><Icon name="folder" size={14} /> Folder</button>
        </div>
      </header>
      {#if kind === "mod" && vanilla}
        <p class="muted small">This is a vanilla {server ? "server" : "instance"}: mods need a mod loader (create a Fabric, Quilt, Forge or NeoForge one).</p>
      {:else if shown.every((i) => i.kind !== kind)}
        <p class="muted small">{filter ? "No matches." : "Nothing installed."}</p>
      {:else}
        <div class="list card">
          {#each shown.filter((i) => i.kind === kind) as i (i.kind + i.filename)}
            <div class={["item", { off: !i.enabled }]}>
              <button class="open" onclick={() => (detail = i)} aria-label="About {i.title}">
              <ContentIcon {id} item={i} />
              <div class="info">
                <div class="line">
                  <b>{i.title}</b>
                  <span class="muted">{i.version}</span>
                  <span class={["tag", { local: !i.source }]} title={i.source ? "" : "Not linked to Modrinth or CurseForge, so Cinder can't update it."}>{site(i)}</span>
                </div>
                <div class="muted small sub">{#if i.authors}<span class="by">by {i.authors}</span>{/if}<span class="mono">{i.filename} · {bytes(i.size)}</span></div>
                {#each i.warnings as w}<div class="warn"><Icon name="alert" size={13} /> {w}</div>{/each}
              </div>
              </button>
              {#if updateFor.has(`${i.kind}/${i.filename}`)}
                <button class="sm primary" disabled={updating} onclick={() => applyUpdates(updateFor.get(`${i.kind}/${i.filename}`))}>
                  Update to {updateFor.get(`${i.kind}/${i.filename}`)!.latest.version_number}
                </button>
              {/if}
              <label class="switch" title={i.enabled ? "Disable" : "Enable"}>
                <input type="checkbox" checked={i.enabled} onchange={() => toggle(i)} />
                <span></span>
              </label>
              <button class="ghost icon" onclick={() => remove(i)} aria-label="Remove {i.title}" title="Remove"><Icon name="trash" size={16} /></button>
            </div>
          {/each}
        </div>
      {/if}
      {#if kind === "mod" && !vanilla && !filter}<Suggestions {id} {name} {items} />{/if}
    </section>
  {/each}
{/if}

{#if detail}
  <Modal title={detail.title} width={560} onclose={() => (detail = null)}>
    <div class="about">
      <div class="top">
        <ContentIcon {id} item={detail} size={72} />
        <div>
          <div class="line"><b>{detail.version || "Unknown version"}</b> <span class={["tag", { local: !detail.source }]}>{site(detail)}</span></div>
          {#if detail.authors}<div class="muted">by {detail.authors}</div>{/if}
        </div>
      </div>
      <p class="desc">{detail.description || "This file doesn't describe itself."}</p>
      {#if !detail.source}
        <p class="muted small">This file isn't linked to Modrinth or CurseForge, so Cinder can't check it for updates. To update it, get the new file from its author, add it here and remove this one.</p>
      {/if}
      <div class="muted small mono file">{detail.filename} · {bytes(detail.size)}{detail.mod_id ? ` · ${detail.mod_id}` : ""}</div>
      <div class="row">
        {#if detail.source}<button disabled={opening} onclick={() => openPage(detail!)}><Icon name="external" size={14} /> {site(detail)} page</button>{/if}
        {#if detail.homepage}<button onclick={() => api.openUrl(detail!.homepage!)} title={detail.homepage}><Icon name="external" size={14} /> Website</button>{/if}
      </div>
    </div>
  </Modal>
{/if}

<style>
  .open {
    all: unset;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 12px;
    flex: 1;
    min-width: 0;
    border-radius: var(--radius-sm);
  }
  .open:focus-visible {
    outline: 2px solid var(--accent);
  }
  .sub {
    display: flex;
    gap: 8px;
    align-items: baseline;
    min-width: 0;
  }
  .by {
    flex-shrink: 0;
    max-width: 45%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .tag.local {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .about {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  .about p {
    margin: 0;
  }
  .top {
    display: flex;
    gap: 14px;
    align-items: center;
  }
  .desc {
    white-space: pre-line;
    line-height: 1.5;
    max-height: 40vh;
    overflow-y: auto;
    user-select: text;
  }
  .file {
    user-select: text;
  }
  .bar {
    display: flex;
    gap: 10px;
    align-items: center;
    flex-wrap: wrap;
    margin-bottom: 18px;
  }
  .search {
    flex: 1;
    min-width: 200px;
    display: flex;
    align-items: center;
    gap: 8px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 0 12px;
    color: var(--text-faint);
  }
  .search input {
    flex: 1;
    border: 0;
    background: transparent;
    padding: 8px 0;
    outline: none;
  }
  section {
    margin-bottom: 20px;
  }
  section header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 8px;
  }
  h3 {
    margin: 0;
    font-size: 15px;
  }
  h3 .muted {
    font-weight: 400;
    margin-left: 4px;
  }
  .row {
    display: flex;
    gap: 6px;
  }
  .sm {
    padding: 4px 10px;
    font-size: 13px;
  }
  .small {
    font-size: 12px;
  }
  .list {
    padding: 4px;
  }
  .item {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
  }
  .item:hover {
    background: var(--surface-2);
  }
  .item.off .open {
    opacity: 0.45;
  }
  .info {
    flex: 1;
    min-width: 0;
  }
  .line {
    display: flex;
    gap: 8px;
    align-items: baseline;
  }
  .line .muted {
    font-size: 13px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tag {
    font-size: 11px;
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--surface-3);
    color: var(--text-dim);
  }
  .mono {
    font-family: var(--mono);
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .warn {
    display: flex;
    align-items: center;
    gap: 5px;
    color: #facc15;
    font-size: 12px;
    margin-top: 2px;
  }
  .switch {
    position: relative;
    width: 36px;
    height: 20px;
    flex-shrink: 0;
    cursor: pointer;
  }
  .switch input {
    opacity: 0;
    width: 0;
    height: 0;
  }
  .switch span {
    position: absolute;
    inset: 0;
    border-radius: 99px;
    background: var(--surface-3);
    transition: background 0.15s;
  }
  .switch span::after {
    content: "";
    position: absolute;
    left: 3px;
    top: 3px;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: var(--text-dim);
    transition: transform 0.15s, background 0.15s;
  }
  .switch input:checked + span {
    background: var(--accent-soft);
  }
  .switch input:checked + span::after {
    transform: translateX(16px);
    background: var(--accent);
  }
  .switch input:focus-visible + span {
    outline: 2px solid var(--accent);
  }
</style>
