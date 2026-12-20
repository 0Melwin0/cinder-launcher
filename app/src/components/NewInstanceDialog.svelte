<script lang="ts">
  import Modal from "./Modal.svelte";
  import Icon from "./Icon.svelte";
  import { api, errorText, type LoaderKind, type LoaderVersion, type VersionView } from "../lib/api";
  import { loaderName } from "../lib/format";
  import { app, go, toast, kickTasks } from "../lib/store.svelte";

  let versions = $state<VersionView[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let snapshots = $state(app.settings?.show_snapshots ?? false);
  let filter = $state("");
  let selected = $state<string | null>(null);
  let name = $state("");
  let nameTouched = $state(false);
  let creating = $state(false);

  // Mod loader and its build for the chosen Minecraft version.
  let loader = $state<"vanilla" | LoaderKind>("vanilla");
  let loaderVersions = $state<LoaderVersion[]>([]);
  let loaderVersion = $state<string | null>(null);
  let loaderLoading = $state(false);
  let loaderError = $state<string | null>(null);
  let request = 0;
  $effect(() => {
    const kind = loader;
    const game = selected;
    loaderVersions = [];
    loaderVersion = null;
    loaderError = null;
    if (kind === "vanilla" || !game) return;
    const mine = ++request;
    loaderLoading = true;
    api
      .loaderVersions(kind, game)
      .then((list) => {
        if (mine !== request) return;
        loaderVersions = list;
        loaderVersion = (list.find((v) => v.recommended) ?? list[0])?.version ?? null;
      })
      .catch((e) => mine === request && (loaderError = errorText(e)))
      .finally(() => mine === request && (loaderLoading = false));
  });
  const ready = $derived(!!selected && !!name.trim() && (loader === "vanilla" || !!loaderVersion));

  $effect(() => {
    const snaps = snapshots;
    loading = true;
    error = null;
    api
      .listVersions(snaps)
      .then((v) => {
        versions = v;
        if (!selected && v.length) selected = v[0].id;
      })
      .catch((e) => (error = errorText(e)))
      .finally(() => (loading = false));
  });

  const shown = $derived(filter ? versions.filter((v) => v.id.includes(filter.trim())) : versions);
  $effect(() => {
    if (!nameTouched) name = selected ? (loader === "vanilla" ? `Minecraft ${selected}` : `${loaderName[loader]} ${selected}`) : "";
  });

  async function create() {
    if (!ready || !selected) return;
    creating = true;
    try {
      const l = loader === "vanilla" ? { type: "vanilla" as const } : { type: loader, version: loaderVersion! };
      const id = await api.createInstance(name.trim(), selected, l);
      kickTasks();
      app.newInstanceOpen = false;
      toast(`Created ${name.trim()}; downloading game files…`, "success");
      go({ name: "instance", id });
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      creating = false;
    }
  }
</script>

<Modal title="New instance" onclose={() => (app.newInstanceOpen = false)} width={560}>
  <div class="form">
    <label class="field">
      <span>Name</span>
      <input bind:value={name} oninput={() => (nameTouched = true)} placeholder="My world" />
    </label>

    <div class="field">
      <span>Mod loader</span>
      <div class="loaders">
        {#each ["vanilla", "fabric", "quilt", "forge", "neoforge"] as const as l}
          <button class={["chip", { active: loader === l }]} onclick={() => (loader = l)}>{loaderName[l]}</button>
        {/each}
        {#if loader !== "vanilla"}
          <div class="lv">
            {#if !selected}
              <span class="muted">Pick a Minecraft version</span>
            {:else if loaderLoading}
              <span class="muted"><Icon name="spinner" size={14} /> Finding {loaderName[loader]} builds…</span>
            {:else if loaderError}
              <span class="error">{loaderError}</span>
            {:else if loaderVersions.length === 0}
              <span class="muted">{loaderName[loader]} has no release for Minecraft {selected}</span>
            {:else}
              <select bind:value={loaderVersion} aria-label="Loader version">
                {#each loaderVersions as v (v.version)}
                  <option value={v.version}>{v.version}{v.recommended ? " (recommended)" : v.stable ? "" : " (beta)"}</option>
                {/each}
              </select>
            {/if}
          </div>
        {/if}
      </div>
    </div>

    <div class="field">
      <div class="row">
        <span>Minecraft version</span>
        <label class="check"><input type="checkbox" bind:checked={snapshots} /> Show snapshots & old versions</label>
      </div>
      <div class="search">
        <Icon name="search" size={16} />
        <input bind:value={filter} placeholder="Filter versions" />
      </div>
      <div class="versions">
        {#if loading}
          <div class="muted pad">Loading versions…</div>
        {:else if error}
          <div class="error pad">{error}</div>
        {:else}
          {#each shown as v (v.id)}
            <button class={["version", { sel: selected === v.id }]} onclick={() => (selected = v.id)}>
              <span class="vid">{v.id}</span>
              {#if v.kind !== "release"}<span class="badge">{v.kind}</span>{/if}
              <span class="date">{v.release_time}</span>
            </button>
          {/each}
        {/if}
      </div>
    </div>

    <div class="actions">
      <button class="ghost" onclick={() => (app.newInstanceOpen = false)}>Cancel</button>
      <button class="primary" onclick={create} disabled={!ready || creating}>
        {creating ? "Creating…" : "Create"}
      </button>
    </div>
  </div>
</Modal>

<style>
  .form {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .loaders {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .lv {
    margin-left: auto;
    display: flex;
    align-items: center;
    font-size: 13px;
  }
  .lv span {
    display: inline-flex;
    gap: 6px;
    align-items: center;
  }
  .lv select {
    padding: 5px 8px;
    max-width: 240px;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-0);
    color: var(--text-dim);
  }
  .search input {
    border: 0;
    background: transparent;
    padding: 9px 0;
    flex: 1;
  }
  .versions {
    height: 240px;
    overflow: auto;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-0);
    padding: 4px;
  }
  .version {
    display: flex;
    width: 100%;
    gap: 10px;
    align-items: center;
    background: transparent;
    border: 0;
    border-radius: var(--radius-sm);
    padding: 8px 10px;
    text-align: left;
    color: var(--text);
    content-visibility: auto;
    contain-intrinsic-size: auto 34px;
  }
  .version:hover {
    background: var(--surface-2);
  }
  .version.sel {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .vid {
    font-weight: 600;
    flex: 1;
  }
  .date {
    color: var(--text-dim);
    font-size: 12px;
  }
  .badge {
    font-size: 11px;
    padding: 2px 6px;
    border-radius: 6px;
    background: var(--surface-3);
    color: var(--text-dim);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .pad {
    padding: 12px;
  }
</style>
