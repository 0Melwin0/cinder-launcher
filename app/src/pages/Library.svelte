<script lang="ts">
  import InstanceIcon from "../components/InstanceIcon.svelte";
  import PlayButton from "../components/PlayButton.svelte";
  import Icon from "../components/Icon.svelte";
  import BedrockCard from "../components/BedrockCard.svelte";
  import PackInstallDialog from "../components/PackInstallDialog.svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { api, type InstanceSummary, type PackPreview, type SortBy } from "../lib/api";
  import { app, go } from "../lib/store.svelte";
  import { duration, loaderName, relativeTime } from "../lib/format";

  let search = $state("");
  let sort = $state<SortBy>("last_played");
  let favoritesOnly = $state(false);
  let category = $state<string | null>(null);
  let categories = $state<string[]>([]);
  let items = $state<InstanceSummary[]>([]);
  let queryMs = $state(0);
  const view = $derived(app.settings?.library_view ?? "grid");

  // Re-query when filters or instances change. The index answers in well under
  // a millisecond, so no debounce is needed.
  $effect(() => {
    const q = { search, sort, favorites_only: favoritesOnly, category };
    void app.instancesVersion;
    const t = performance.now();
    api.listInstances(q).then((r) => {
      items = r;
      queryMs = performance.now() - t;
    });
  });
  $effect(() => {
    void app.instancesVersion;
    api.categories().then((c) => (categories = c));
  });

  // Import a modpack file (.mrpack from Modrinth, .zip from CurseForge or Prism).
  let importing = $state<Promise<PackPreview> | null>(null);
  async function importPack() {
    const path = await open({ multiple: false, filters: [{ name: "Modpacks", extensions: ["mrpack", "zip"] }] });
    if (typeof path === "string") importing = api.packReadFile(path);
  }

  async function setView(v: "grid" | "list") {
    if (!app.settings) return;
    app.settings.library_view = v;
    app.settings = await api.saveSettings(app.settings);
  }

  async function toggleFavorite(e: MouseEvent, i: InstanceSummary) {
    e.stopPropagation();
    await api.updateInstance(i.id, { favorite: !i.favorite });
  }
</script>

<div class="page">
  <div class="toolbar">
    <h1>Library</h1>
    <div class="search">
      <Icon name="search" size={16} />
      <input bind:value={search} placeholder="Search instances, versions, loaders" />
      {#if search}<button class="ghost icon sm" onclick={() => (search = "")} aria-label="Clear"><Icon name="x" size={14} /></button>{/if}
    </div>
    <select bind:value={sort} aria-label="Sort">
      <option value="last_played">Recently played</option>
      <option value="name">Name</option>
      <option value="created">Recently added</option>
      <option value="version">Minecraft version</option>
    </select>
    <select bind:value={category} aria-label="Category">
      <option value={null}>All categories</option>
      {#each categories as c}<option value={c}>{c}</option>{/each}
    </select>
    <button class={["chip", { active: favoritesOnly }]} onclick={() => (favoritesOnly = !favoritesOnly)}>
      <Icon name="star" size={14} fill={favoritesOnly} /> Favorites
    </button>
    <div class="seg">
      <button class={[{ active: view === "grid" }]} onclick={() => setView("grid")} aria-label="Grid view"><Icon name="grid" size={16} /></button>
      <button class={[{ active: view === "list" }]} onclick={() => setView("list")} aria-label="List view"><Icon name="list" size={16} /></button>
    </div>
    <button onclick={importPack} title="Import a modpack or instance exported from Modrinth (.mrpack), CurseForge or Prism Launcher (.zip)"><Icon name="download" size={16} /> Import…</button>
    <button class="primary" onclick={() => (app.newInstanceOpen = true)}><Icon name="plus" size={16} /> New</button>
  </div>
  <div class="meta muted">{items.length} instance{items.length === 1 ? "" : "s"} · {queryMs.toFixed(1)} ms</div>

  {#if items.length === 0}
    <div class="empty muted">
      {search || favoritesOnly || category ? "No instances match these filters." : "No instances yet. Create one to get started."}
    </div>
  {:else if view === "grid"}
    <div class="grid">
      {#each items as i (i.id)}
        <div class="card-i" onclick={() => go({ name: "instance", id: i.id })} role="button" tabindex="0" onkeydown={(e) => e.key === "Enter" && go({ name: "instance", id: i.id })}>
          <div class="top">
            <InstanceIcon id={i.id} name={i.name} icon={i.icon} size={64} />
            <button class={["fav", { on: i.favorite }]} onclick={(e) => toggleFavorite(e, i)} aria-label="Favorite"><Icon name="star" size={16} fill={i.favorite} /></button>
          </div>
          <div class="name">{i.name}</div>
          <div class="sub muted">{loaderName[i.loader]} {i.game_version}{i.mod_count ? ` · ${i.mod_count} mods` : ""}</div>
          <div class="bottom">
            <span class="muted small">{relativeTime(i.last_played)}</span>
            <PlayButton id={i.id} name={i.name} compact />
          </div>
        </div>
      {/each}
    </div>
  {:else}
    <div class="table card">
      <div class="tr th muted"><span></span><span>Name</span><span>Version</span><span>Mods</span><span>Played</span><span>Last played</span><span></span></div>
      {#each items as i (i.id)}
        <div class="tr" onclick={() => go({ name: "instance", id: i.id })} role="button" tabindex="0" onkeydown={(e) => e.key === "Enter" && go({ name: "instance", id: i.id })}>
          <InstanceIcon id={i.id} name={i.name} icon={i.icon} size={32} />
          <span class="name">{#if i.favorite}<Icon name="star" size={13} fill />{/if}{i.name}{#if i.category}<span class="tag">{i.category}</span>{/if}</span>
          <span>{loaderName[i.loader]} {i.game_version}</span>
          <span>{i.mod_count || "–"}</span>
          <span>{i.play_time_secs ? duration(i.play_time_secs) : "–"}</span>
          <span class="muted">{relativeTime(i.last_played)}</span>
          <PlayButton id={i.id} name={i.name} compact />
        </div>
      {/each}
    </div>
  {/if}
  {#if !search && !favoritesOnly && !category}<div class="bedrock"><BedrockCard hint /></div>{/if}
</div>

{#if importing}
  <PackInstallDialog pending={importing} title="Reading the pack" onclose={() => (importing = null)} />
{/if}

<style>
  .bedrock {
    margin-top: 18px;
  }
  .toolbar {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  h1 {
    font-size: 22px;
    margin: 0 10px 0 0;
  }
  .search {
    flex: 1;
    min-width: 200px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 6px 0 12px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-1);
    color: var(--text-dim);
  }
  .search input {
    flex: 1;
    border: 0;
    background: transparent;
    padding: 9px 0;
  }
  .meta {
    font-size: 12px;
    margin: 10px 0 14px;
  }
  .seg {
    display: flex;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    overflow: hidden;
  }
  .seg button {
    border: 0;
    border-radius: 0;
    background: var(--surface-1);
    color: var(--text-dim);
    padding: 8px 10px;
  }
  .seg button.active {
    background: var(--surface-3);
    color: var(--text);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    gap: 12px;
  }
  .card-i {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px;
    border-radius: var(--radius);
    background: var(--surface-1);
    border: 1px solid var(--border);
    cursor: pointer;
    transition: transform 0.15s, background 0.15s, border-color 0.15s;
    /* Off-screen cards skip layout and paint: smooth with hundreds of instances. */
    content-visibility: auto;
    contain-intrinsic-size: auto 186px;
  }
  .card-i:hover {
    background: var(--surface-2);
    border-color: var(--border-strong);
    transform: translateY(-2px);
  }
  .top {
    display: flex;
    justify-content: space-between;
    align-items: flex-start;
    margin-bottom: 8px;
  }
  .fav {
    border: 0;
    background: transparent;
    color: var(--text-faint);
    padding: 4px;
    opacity: 0;
    transition: opacity 0.15s;
  }
  .card-i:hover .fav,
  .fav.on {
    opacity: 1;
  }
  .fav.on {
    color: #facc15;
  }
  .name {
    font-weight: 650;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .sub {
    font-size: 12px;
  }
  .bottom {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-top: 10px;
  }
  .small {
    font-size: 12px;
  }
  .table {
    padding: 4px;
  }
  .tr {
    display: grid;
    grid-template-columns: 40px 2.2fr 1.2fr 0.6fr 0.9fr 1fr 44px;
    align-items: center;
    gap: 10px;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    cursor: pointer;
    font-size: 13px;
    content-visibility: auto;
    contain-intrinsic-size: auto 48px;
  }
  .tr:not(.th):hover {
    background: var(--surface-2);
  }
  .th {
    cursor: default;
    font-size: 12px;
  }
  .name :global(svg) {
    color: #facc15;
  }
  .tag {
    font-size: 11px;
    font-weight: 500;
    padding: 1px 7px;
    border-radius: 6px;
    background: var(--surface-3);
    color: var(--text-dim);
  }
  .empty {
    padding: 80px 0;
    text-align: center;
  }
</style>
