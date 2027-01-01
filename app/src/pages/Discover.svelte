<script lang="ts">
  import { untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "../components/Icon.svelte";
  import Modal from "../components/Modal.svelte";
  import PackInstallDialog from "../components/PackInstallDialog.svelte";
  import {
    CURSEFORGE_APPLY_URL, CURSEFORGE_READY, api,
    errorText,
    type ContentKind,
    type ContentSort,
    type InstallPlan,
    type LoaderKind,
    type PackPreview,
    type Project,
    type ProjectVersion,
    type Provider,
    type SearchHit,
  } from "../lib/api";
  import { app, go, toast } from "../lib/store.svelte";
  import { loaderName } from "../lib/format";

  let { instanceId }: { instanceId?: string } = $props();

  const PAGE = 24;
  const kinds: [ContentKind, string][] = [
    ["mod", "Mods"],
    ["resourcepack", "Resource packs"],
    ["shaderpack", "Shaders"],
    ["modpack", "Modpacks"],
  ];

  let provider = $state<Provider>("modrinth");
  let kind = $state<ContentKind>("mod");
  let text = $state("");
  let sort = $state<ContentSort>("relevance");
  // Category filter: loaded per provider and kind.
  let cats = $state<{ id: string; name: string; group: string }[]>([]);
  let picked = $state<string[]>([]);
  $effect(() => {
    const p = provider, k = kind;
    picked = [];
    cats = [];
    api.contentCategories(p, k).then((c) => { if (p === provider && k === kind) cats = c; }).catch(() => {});
  });
  function toggleCat(id: string) {
    picked = picked.includes(id) ? picked.filter((c) => c !== id) : [...picked, id];
  }
  let target = $state<string>(untrack(() => instanceId ?? app.recent.find((i) => i.loader !== "vanilla")?.id ?? ""));
  let hits = $state<SearchHit[]>([]);
  let total = $state(0);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let cfKey = $state<boolean | null>(null);
  let installed = $state(new Set<string>());
  let busy = $state(new Set<string>());

  const isServer = $derived(app.servers.some((s) => s.id === target));
  const inst = $derived(app.recent.find((i) => i.id === target) ?? app.servers.find((i) => i.id === target) ?? null);
  // Servers take mods only.
  const shownKinds = $derived(isServer ? kinds.filter(([k]) => k === "mod") : kinds);
  $effect(() => {
    if (isServer && kind !== "mod") kind = "mod";
  });
  const modsBlocked = $derived(kind === "mod" && inst?.loader === "vanilla");
  // Modpacks install as their own instance, so the target instance doesn't filter them.
  const isPack = $derived(kind === "modpack");

  // Version and loader filters. Until one is picked they follow the target
  // instance; "" = any. Picks stay when switching between kinds.
  const loaders: LoaderKind[] = ["fabric", "forge", "neoforge", "quilt"];
  let pickedVersion = $state<string | null>(null);
  let pickedLoader = $state<string | null>(null);
  const instVersion = $derived(isPack ? "" : (inst?.game_version ?? ""));
  const instLoader = $derived(isPack || !inst || inst.loader === "vanilla" ? "" : inst.loader);
  const gameVersion = $derived(pickedVersion ?? instVersion);
  const hasLoader = $derived(kind === "mod" || isPack);
  const loader = $derived(hasLoader ? (pickedLoader ?? instLoader) : "");
  const offTarget = $derived(!!inst && !isPack && (gameVersion !== instVersion || (hasLoader && loader !== instLoader)));
  let releases = $state<string[]>([]);
  api.listVersions(false).then((v) => (releases = v.filter((x) => x.kind === "release").map((x) => x.id))).catch(() => {});
  // The current choice may be a snapshot, or the list may not have loaded.
  const versionOptions = $derived(gameVersion && !releases.includes(gameVersion) ? [gameVersion, ...releases] : releases);
  function followInstance() {
    pickedVersion = null;
    pickedLoader = null;
  }
  const filterText = $derived([gameVersion && `Minecraft ${gameVersion}`, loader && loaderName[loader]].filter(Boolean).join(" with "));

  /** The pack's newest version that fits the filters (null = newest of all). */
  async function packVersion(h: SearchHit): Promise<string | null> {
    if (!gameVersion && !loader) return null;
    const wanted = filterText;
    const fits = await api.contentVersions(h.provider, h.id, "modpack", { gameVersion: gameVersion || undefined, loader: loader || undefined });
    const v = fits.find((v) => v.channel === "release") ?? fits[0];
    if (!v) throw new Error(`${h.title} has no version for ${wanted}.`);
    return v.id;
  }
  let packJob = $state<{ pending: Promise<PackPreview>; title: string } | null>(null);
  function installPack(h: SearchHit, version: string | null = null) {
    detail = null;
    const pick = version ? Promise.resolve(version) : packVersion(h);
    packJob = { pending: pick.then((v) => api.packFetch(h.provider, h.id, v, h.title, h.icon_url)), title: `Getting ${h.title}` };
  }

  api.curseforgeStatus().then((s) => (cfKey = s.has_key)).catch(() => (cfKey = false));

  // ---- search ---------------------------------------------------------------
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;
  async function search(append = false) {
    const mine = ++seq;
    if (provider === "curseforge" && cfKey === false) {
      hits = [];
      total = 0;
      return;
    }
    loading = true;
    try {
      const page = await api.contentSearch(provider, {
        text,
        kind,
        game_version: gameVersion || null,
        loader: loader || null,
        sort,
        categories: picked,
        server: isServer,
        offset: append ? hits.length : 0,
        limit: PAGE,
      });
      if (mine !== seq) return;
      hits = append ? [...hits, ...page.hits] : page.hits;
      total = page.total;
      error = null;
    } catch (e) {
      if (mine === seq) error = errorText(e);
    } finally {
      if (mine === seq) loading = false;
    }
  }
  $effect(() => {
    // Re-search when any filter changes; typing is debounced.
    void [provider, kind, sort, gameVersion, loader, cfKey, picked, isServer];
    untrack(() => search());
  });
  function onInput() {
    clearTimeout(timer);
    timer = setTimeout(() => search(), 280);
  }

  // ---- what's already in the target instance --------------------------------
  async function refreshInstalled() {
    if (!target) {
      installed = new Set();
      return;
    }
    try {
      const items = await api.contentList(target);
      installed = new Set(items.filter((i) => i.source).map((i) => `${i.source!.provider}:${i.source!.project_id}`));
    } catch {
      installed = new Set();
    }
  }
  $effect(() => {
    void target;
    untrack(refreshInstalled);
  });
  $effect(() => {
    const un = listen<string>("content-changed", (e) => {
      if (e.payload === target) refreshInstalled();
    });
    return () => {
      un.then((f) => f());
    };
  });

  // ---- install flow ---------------------------------------------------------
  let plan = $state<{ plan: InstallPlan; provider: Provider; kind: ContentKind; project: string; version: string | null; title: string } | null>(null);
  let planBusy = $state(false);

  async function install(p: Provider, k: ContentKind, project: string, title: string, version: string | null = null) {
    if (!inst) {
      toast("Pick an instance to install into first.", "error");
      return;
    }
    const key = `${p}:${project}`;
    busy = new Set(busy).add(key);
    try {
      const pl = await api.contentPlan(inst.id, p, k, project, version);
      if (pl.files.length === 0 && pl.conflicts.length === 0) {
        toast(`${title} is already installed in ${inst.name}.`);
      } else if (pl.files.length <= 1 && pl.conflicts.length === 0) {
        await runInstall(p, k, project, version, title);
      } else {
        plan = { plan: pl, provider: p, kind: k, project, version, title };
      }
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      const next = new Set(busy);
      next.delete(key);
      busy = next;
    }
  }

  async function runInstall(p: Provider, k: ContentKind, project: string, version: string | null, title: string) {
    const files = await api.contentInstall(target, p, k, project, version);
    if (files.length) toast(`Installed ${title}${files.length > 1 ? ` and ${files.length - 1} dependenc${files.length === 2 ? "y" : "ies"}` : ""} into ${inst?.name}.`, "success");
  }

  async function confirmPlan() {
    if (!plan) return;
    planBusy = true;
    try {
      await runInstall(plan.provider, plan.kind, plan.project, plan.version, plan.title);
      // Keep the dialog open while manual downloads are still to do.
      if (!plan.plan.conflicts.some((c) => c.type === "manual_download")) plan = null;
      else plan.plan.files = [];
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      planBusy = false;
    }
  }

  async function addDownloaded() {
    if (!plan) return;
    const picked = await open({ multiple: true, filters: [{ name: "Mods and packs", extensions: ["jar", "zip"] }] });
    if (!picked) return;
    try {
      const n = await api.contentAddFiles(target, plan.kind, Array.isArray(picked) ? picked : [picked]);
      toast(`Added ${n} file${n === 1 ? "" : "s"}.`, "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    }
  }

  // ---- project details ------------------------------------------------------
  let detail = $state<{ hit: SearchHit; project: Project | null; versions: ProjectVersion[] | null; error: string | null; tab: "about" | "versions" } | null>(null);

  async function openDetail(hit: SearchHit) {
    detail = { hit, project: null, versions: null, error: null, tab: "about" };
    try {
      const [project, versions] = await Promise.all([
        api.contentProject(hit.provider, hit.id),
        // Only what can be installed: fits the target, or else the filters.
        api.contentVersions(
          hit.provider,
          hit.id,
          hit.kind,
          target && !modsBlocked && hit.kind !== "modpack" ? { instanceId: target } : { gameVersion: gameVersion || undefined, loader: loader || undefined },
        ),
      ]);
      if (detail?.hit.id === hit.id) {
        detail.project = project;
        detail.versions = versions;
      }
    } catch (e) {
      if (detail?.hit.id === hit.id) detail.error = errorText(e);
    }
  }

  const fmt = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });
  function ago(iso: string) {
    const d = (Date.now() - Date.parse(iso)) / 86400000;
    if (!isFinite(d)) return "";
    if (d < 1) return "today";
    if (d < 30) return `${Math.floor(d)} d ago`;
    if (d < 365) return `${Math.floor(d / 30)} mo ago`;
    return `${Math.floor(d / 365)} y ago`;
  }
</script>

<div class="page">
  <header class="top">
    <h1>Discover</h1>
    <label class="target">
      <span class="muted">Install into</span>
      <select bind:value={target} onchange={followInstance}>
        <option value="">No instance (browse everything)</option>
        {#each app.recent as i (i.id)}
          <option value={i.id}>{i.name} · {i.game_version} {loaderName[i.loader] ?? i.loader}</option>
        {/each}
        {#if app.servers.length}
          <optgroup label="Servers">
            {#each app.servers as i (i.id)}
              <option value={i.id}>{i.name} · {i.game_version} {loaderName[i.loader] ?? i.loader}</option>
            {/each}
          </optgroup>
        {/if}
      </select>
    </label>
  </header>

  <div class="toolbar">
    <div class="seg">
      {#each [["modrinth", "Modrinth", false], ["curseforge", "CurseForge", !CURSEFORGE_READY]] as [p, label, soon]}
        <button class={[{ on: provider === p }]} disabled={!!soon} onclick={() => (provider = p as Provider)}>{label}{#if soon}<span class="soon">Coming soon</span>{/if}</button>
      {/each}
    </div>
    <div class="seg">
      {#each shownKinds as [k, label]}
        <button class={[{ on: kind === k }]} onclick={() => (kind = k)}>{label}</button>
      {/each}
    </div>
    <div class="search">
      <Icon name="search" size={16} />
      <input placeholder="Search {kinds.find((k) => k[0] === kind)?.[1].toLowerCase()}…" bind:value={text} oninput={onInput} />
    </div>
    <div class="filters">
      <select class={{ set: !!gameVersion }} value={gameVersion} onchange={(e) => (pickedVersion = e.currentTarget.value)} aria-label="Minecraft version">
        <option value="">Any version</option>
        {#each versionOptions as v (v)}<option value={v}>{v}</option>{/each}
      </select>
      {#if hasLoader}
        <select class={{ set: !!loader }} value={loader} onchange={(e) => (pickedLoader = e.currentTarget.value)} aria-label="Mod loader">
          <option value="">Any loader</option>
          {#each loaders as l (l)}<option value={l}>{loaderName[l]}</option>{/each}
        </select>
      {/if}
      <select bind:value={sort} aria-label="Sort by">
        <option value="relevance">{provider === "curseforge" ? "Popular" : "Relevance"}</option>
        <option value="downloads">Most downloaded</option>
        <option value="follows">{provider === "curseforge" ? "Top rated" : "Most followed"}</option>
        <option value="updated">Recently updated</option>
        <option value="newest">Newest</option>
      </select>
    </div>
  </div>

  {#if cats.length}
    <div class="cats">
      <Icon name="filter" size={14} />
      {#each cats as c (c.id)}
        <button class={["chip", "sm", { active: picked.includes(c.id) }]} onclick={() => toggleCat(c.id)} title={c.group}>{c.name}</button>
      {/each}
      {#if picked.length}<button class="ghost sm" onclick={() => (picked = [])}>Clear</button>{/if}
    </div>
  {/if}

  {#if isPack}
    <p class="muted hint">
      A modpack installs as a new instance with everything it needs.{#if filterText}{" "}You get its newest stable version for {filterText}, or a beta if there is none.{/if}
    </p>
  {:else if inst && offTarget}
    <p class="muted hint">
      These filters differ from <b>{inst.name}</b> (Minecraft {inst.game_version}{instLoader ? `, ${loaderName[instLoader]}` : ""}), so some results may have no version that fits it.
      <button class="ghost sm" onclick={followInstance}>Match {inst.name}</button>
    </p>
  {:else if inst}
    <p class="muted hint">
      Showing what fits <b>{inst.name}</b>: Minecraft {inst.game_version}{kind === "mod" && inst.loader !== "vanilla" ? `, ${loaderName[inst.loader]}` : ""}.
      {#if isServer && !modsBlocked}{provider === "modrinth" ? "Client-only mods are left out." : "CurseForge doesn't say which mods are client-only, so check before you add one."}{/if}
      {#if modsBlocked}Mods need a mod loader; this {isServer ? "server" : "instance"} is vanilla, so you can browse but not install mods.{/if}
    </p>
  {/if}

  {#if provider === "curseforge" && loader && !gameVersion}
    <p class="muted hint">CurseForge only filters by loader when you also pick a Minecraft version.</p>
  {/if}

  {#if provider === "curseforge" && cfKey === false}
    <div class="card empty">
      <Icon name="alert" size={32} />
      <h2>CurseForge needs an API key</h2>
      <p class="muted">
        CurseForge only allows apps to use its API with a key, and keys may not be built into open-source apps. Apply for
        one with CurseForge's form; once they approve it, add it in Settings. Modrinth works without one.
      </p>
      <div class="row">
        <button class="primary" onclick={() => go({ name: "settings" })}>Open Settings</button>
        <button onclick={() => api.openUrl(CURSEFORGE_APPLY_URL)}><Icon name="external" size={15} /> Apply for a key</button>
      </div>
    </div>
  {:else if error}
    <div class="card empty"><Icon name="alert" size={28} /><p class="error">{error}</p><button onclick={() => search()}>Try again</button></div>
  {:else}
    <div class="grid">
      {#each hits as h (h.provider + h.id)}
        <article class="card hit">
          <button class="open" onclick={() => openDetail(h)} aria-label="Details for {h.title}">
            {#if h.icon_url}<img src={h.icon_url} alt="" loading="lazy" />{:else}<div class="noicon"><Icon name="cube" size={26} /></div>{/if}
            <div class="meta">
              <b>{h.title}</b>
              <span class="muted small">by {h.author || "unknown"} · {fmt.format(h.downloads)} downloads{h.follows != null ? ` · ${fmt.format(h.follows)} followers` : ""} · {ago(h.updated)}</span>
              <p class="desc">{h.description}</p>
            </div>
          </button>
          <div class="foot">
            <div class="chips">{#each h.categories.slice(0, 3) as c}<span class="chip">{c}</span>{/each}</div>
            {#if h.kind === "modpack"}
              <button class="primary small-btn" onclick={() => installPack(h)}><Icon name="download" size={14} /> Install</button>
            {:else if installed.has(`${h.provider}:${h.id}`)}
              <span class="installed"><Icon name="check" size={15} /> Installed</span>
            {:else}
              <button
                class="primary small-btn"
                disabled={!inst || modsBlocked || busy.has(`${h.provider}:${h.id}`)}
                onclick={() => install(h.provider, h.kind, h.id, h.title)}
              >
                {#if busy.has(`${h.provider}:${h.id}`)}<Icon name="spinner" size={14} />{:else}<Icon name="download" size={14} />{/if} Install
              </button>
            {/if}
          </div>
        </article>
      {:else}
        {#if !loading}<p class="muted">Nothing found.</p>{/if}
      {/each}
    </div>
    {#if loading}
      <p class="muted center"><Icon name="spinner" size={16} /> Searching {provider === "modrinth" ? "Modrinth" : "CurseForge"}…</p>
    {:else if hits.length < total}
      <div class="center"><button onclick={() => search(true)}>Load more ({total - hits.length} left)</button></div>
    {/if}
  {/if}
</div>

{#if detail}
  <Modal title={detail.hit.title} width={720} onclose={() => (detail = null)}>
    <div class="detail">
      <div class="dhead">
        {#if detail.hit.icon_url}<img src={detail.hit.icon_url} alt="" />{/if}
        <div>
          <p>{detail.hit.description}</p>
          <span class="muted small">
            by {detail.hit.author || detail.project?.author || "unknown"} · {fmt.format(detail.hit.downloads)} downloads{detail.project?.license ? ` · ${detail.project.license}` : ""}
          </span>
          <div class="row links">
            {#if detail.project?.page_url}<button class="ghost" onclick={() => api.openUrl(detail!.project!.page_url)}><Icon name="external" size={14} /> Project page</button>{/if}
            {#if detail.project?.source_url}<button class="ghost" onclick={() => api.openUrl(detail!.project!.source_url!)}><Icon name="external" size={14} /> Source</button>{/if}
            {#if detail.project?.issues_url}<button class="ghost" onclick={() => api.openUrl(detail!.project!.issues_url!)}><Icon name="external" size={14} /> Issues</button>{/if}
          </div>
        </div>
      </div>
      <nav class="tabs">
        <button class={[{ active: detail.tab === "about" }]} onclick={() => (detail!.tab = "about")}>About</button>
        <button class={[{ active: detail.tab === "versions" }]} onclick={() => (detail!.tab = "versions")}>
          Versions{detail.versions ? ` (${detail.versions.length})` : ""}
        </button>
      </nav>
      {#if detail.error}
        <p class="error">{detail.error}</p>
      {:else if !detail.project}
        <p class="muted"><Icon name="spinner" size={16} /> Loading…</p>
      {:else if detail.tab === "about"}
        <div class="body">{detail.project.body || detail.project.description}</div>
      {:else}
        <div class="versions">
          {#each detail.versions ?? [] as v (v.id)}
            <div class="ver">
              <div>
                <b>{v.version_number}</b>
                <span class={["chan", v.channel]}>{v.channel}</span>
                <div class="muted small">
                  {v.game_versions.slice(0, 6).join(", ")}{v.game_versions.length > 6 ? "…" : ""} · {v.loaders.join(", ")} · {ago(v.published)}
                </div>
              </div>
              {#if detail.hit.kind === "modpack"}
                <button onclick={() => installPack(detail!.hit, v.id)}>Install</button>
              {:else}
                <button disabled={!inst || modsBlocked} onclick={() => install(detail!.hit.provider, detail!.hit.kind, detail!.hit.id, detail!.hit.title, v.id)}>Install</button>
              {/if}
            </div>
          {:else}
            <p class="muted">{inst && !modsBlocked && detail.hit.kind !== "modpack" ? `No version fits ${inst.name}.` : filterText ? `No version for ${filterText}.` : "No versions."}</p>
          {/each}
        </div>
      {/if}
    </div>
  </Modal>
{/if}

{#if packJob}
  <PackInstallDialog pending={packJob.pending} title={packJob.title} onclose={() => (packJob = null)} />
{/if}

{#if plan}
  <Modal title="Install {plan.title}" width={560} onclose={() => (plan = null)}>
    <div class="plan">
      {#if plan.plan.files.length}
        <p class="muted">These files go into <b>{inst?.name}</b>:</p>
        <ul>
          {#each plan.plan.files as f}
            <li>
              <b>{f.title}</b> {f.version.version_number}
              {#if f.required_by}<span class="muted"> · needed by {f.required_by}</span>{/if}
              {#if f.replaces}<span class="muted"> · replaces {f.replaces}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      {#if plan.plan.already_installed.length}
        <p class="muted small">Already installed: {plan.plan.already_installed.join(", ")}</p>
      {/if}
      {#each plan.plan.conflicts as c}
        <div class="conflict">
          <Icon name="alert" size={16} />
          {#if c.type === "missing"}
            <span>No version of <b>{c.title}</b> fits this instance{c.required_by ? ` (needed by ${c.required_by})` : ""}. It may not work without it.</span>
          {:else if c.type === "incompatible"}
            <span><b>{c.title}</b> is marked incompatible with <b>{c.with}</b>.</span>
          {:else}
            <div>
              <span>
                <b>{c.title}</b>: the author only allows downloads from the CurseForge website. Download <span class="mono">{c.filename}</span> there, then
                add it here.
              </span>
              <div class="row">
                <button onclick={() => api.openUrl(c.page_url)}><Icon name="external" size={14} /> Open download page</button>
                <button onclick={addDownloaded}><Icon name="plus" size={14} /> Add downloaded file…</button>
              </div>
            </div>
          {/if}
        </div>
      {/each}
      <div class="row end">
        <button onclick={() => (plan = null)}>{plan.plan.files.length ? "Cancel" : "Done"}</button>
        {#if plan.plan.files.length}
          <button class="primary" disabled={planBusy} onclick={confirmPlan}>
            {#if planBusy}<Icon name="spinner" size={14} />{/if} Install {plan.plan.files.length} file{plan.plan.files.length === 1 ? "" : "s"}
          </button>
        {/if}
      </div>
    </div>
  </Modal>
{/if}

<style>
  .cats {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    align-items: center;
    margin: 10px 0 4px;
    color: var(--text-faint);
  }
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    margin-bottom: 14px;
  }
  h1 {
    font-size: 22px;
    margin: 0;
  }
  .target {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .target select {
    min-width: 260px;
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
    align-items: center;
  }
  .seg {
    display: flex;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 3px;
  }
  .seg button {
    border: 0;
    background: transparent;
    padding: 6px 12px;
    border-radius: 7px;
    color: var(--text-dim);
  }
  .seg button.on {
    background: var(--accent-soft);
    color: var(--accent);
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
    padding: 9px 0;
    outline: none;
  }
  .filters {
    display: flex;
    gap: 10px;
  }
  .toolbar select.set {
    border-color: var(--accent);
    color: var(--accent);
  }
  .toolbar select.set option {
    color: var(--text);
  }
  .hint {
    margin: 12px 0 0;
    font-size: 13px;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(330px, 1fr));
    gap: 12px;
    margin-top: 16px;
  }
  .hit {
    display: flex;
    flex-direction: column;
    padding: 0;
    overflow: hidden;
    transition: border-color 0.12s;
  }
  .hit:hover {
    border-color: var(--border-strong);
  }
  .open {
    all: unset;
    cursor: pointer;
    display: flex;
    gap: 12px;
    padding: 14px 14px 8px;
    flex: 1;
  }
  .open img,
  .noicon {
    width: 56px;
    height: 56px;
    border-radius: var(--radius-sm);
    flex-shrink: 0;
    object-fit: cover;
    background: var(--surface-2);
  }
  .noicon {
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }
  .meta {
    display: flex;
    flex-direction: column;
    gap: 3px;
    min-width: 0;
  }
  .small {
    font-size: 12px;
  }
  .desc {
    margin: 4px 0 0;
    color: var(--text-dim);
    font-size: 13px;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 8px 14px 12px;
    gap: 8px;
  }
  .chips {
    display: flex;
    gap: 5px;
    overflow: hidden;
  }
  .chip {
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 99px;
    background: var(--surface-2);
    color: var(--text-dim);
    white-space: nowrap;
  }
  .small-btn {
    padding: 5px 12px;
    font-size: 13px;
  }
  .installed {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--accent);
    font-size: 13px;
  }
  .center {
    display: flex;
    justify-content: center;
    align-items: center;
    gap: 8px;
    margin-top: 18px;
  }
  .empty {
    margin-top: 18px;
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 8px;
    padding: 44px 40px;
    color: var(--text-dim);
  }
  .empty h2 {
    color: var(--text);
    font-size: 17px;
    margin: 4px 0 0;
  }
  .empty p {
    max-width: 560px;
  }
  .row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 8px;
  }
  .row.end {
    justify-content: flex-end;
    margin-top: 16px;
  }
  .detail {
    display: flex;
    flex-direction: column;
    gap: 12px;
    max-height: 70vh;
  }
  .dhead {
    display: flex;
    gap: 14px;
  }
  .dhead img {
    width: 72px;
    height: 72px;
    border-radius: var(--radius);
  }
  .dhead p {
    margin: 0 0 4px;
  }
  .links {
    margin-top: 6px;
  }
  .links button {
    padding: 4px 10px;
    font-size: 13px;
  }
  .tabs {
    display: flex;
    gap: 4px;
    border-bottom: 1px solid var(--border);
  }
  .tabs button {
    border: 0;
    background: transparent;
    border-radius: 0;
    padding: 8px 12px;
    color: var(--text-dim);
    border-bottom: 2px solid transparent;
  }
  .tabs button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .body {
    white-space: pre-wrap;
    overflow-y: auto;
    color: var(--text-dim);
    line-height: 1.55;
    user-select: text;
    padding-right: 6px;
  }
  .versions {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding-right: 6px;
  }
  .ver {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 8px 10px;
    background: var(--surface-2);
    border-radius: var(--radius-sm);
  }
  .chan {
    font-size: 11px;
    margin-left: 6px;
    padding: 1px 7px;
    border-radius: 99px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .chan.beta {
    background: rgba(250, 204, 21, 0.12);
    color: #facc15;
  }
  .chan.alpha {
    background: rgba(248, 113, 113, 0.12);
    color: #f87171;
  }
  .plan ul {
    margin: 6px 0 10px;
    padding-left: 20px;
    line-height: 1.7;
  }
  .conflict {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 12px;
    margin-top: 8px;
    border-radius: var(--radius-sm);
    background: rgba(250, 204, 21, 0.08);
    color: #fde68a;
  }
  .conflict span {
    color: var(--text);
  }
</style>
