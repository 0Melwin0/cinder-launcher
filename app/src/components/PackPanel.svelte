<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, CURSEFORGE_READY, errorText, type PackStatus, type ProjectVersion, type UpdatePlan, type UpdatePreview } from "../lib/api";
  import { go, toast, kickTasks } from "../lib/store.svelte";
  import { loaderName } from "../lib/format";

  let { id, running }: { id: string; running: boolean } = $props();

  let pack = $state<PackStatus | null>(null);
  let versions = $state<ProjectVersion[] | null>(null);
  let checking = $state(false);
  let preview = $state<UpdatePreview | null>(null);
  let previewing = $state(false);
  let applying = $state(false);

  async function load() {
    try {
      pack = await api.packStatus(id);
    } catch {
      pack = null;
    }
  }
  $effect(() => {
    void id;
    load();
    const un = listen<string>("content-changed", (e) => {
      if (e.payload === id) load();
    });
    return () => {
      un.then((f) => f());
    };
  });

  let getting = $state(false);
  let hasKey = $state(false);
  api.curseforgeStatus().then((s) => (hasKey = CURSEFORGE_READY && s.has_key)).catch(() => {});
  async function getMissing() {
    getting = true;
    kickTasks();
    try {
      const left = await api.packGetMissing(id);
      toast(left ? `Done. ${left} can only be downloaded from the website.` : "All of the pack's mods are here.", "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      getting = false;
      await load();
    }
  }
  async function dismiss() {
    await api.packDismissMissing(id).catch((e) => toast(errorText(e), "error"));
    await load();
  }

  const latest = $derived(versions?.[0] ?? null);
  const upToDate = $derived(!!latest && !!pack?.source && latest.id === pack.source.version_id);

  async function check() {
    checking = true;
    try {
      versions = await api.packVersions(id);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      checking = false;
    }
  }

  async function plan(versionId: string | null, path: string | null) {
    previewing = true;
    try {
      preview = await api.packPlanUpdate(id, versionId, path);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      previewing = false;
    }
  }
  async function fromFile() {
    const path = await open({ multiple: false, filters: [{ name: "Modpacks", extensions: ["mrpack", "zip"] }] });
    if (typeof path === "string") plan(null, path);
  }

  async function apply() {
    if (!preview) return;
    applying = true;
    kickTasks();
    try {
      await api.packApplyUpdate(id, preview.path, preview.source);
      toast(`Updated to ${preview.plan.to_version}.`);
      preview = null;
      versions = null;
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      applying = false;
    }
  }
  const loader = (l: { kind: string; version: string } | null) => (l ? `${loaderName[l.kind] ?? l.kind} ${l.version}` : "none");
</script>

{#if pack}
  <section class="card pad pack">
    <div class="head">
      <Icon name="package" size={20} />
      <div class="grow">
        <b>{pack.name}</b> <span class="muted">{pack.version}</span>
        <div class="muted small">
          Modpack from {pack.source ? (pack.source.provider === "modrinth" ? "Modrinth" : "CurseForge") : { modrinth: "a Modrinth file", curseforge: "a CurseForge file", prism: "a Prism Launcher export" }[pack.format]} · {pack.files} mods and packs · {pack.configs} other files{pack.memory_mb ? ` · ${pack.memory_mb.toLocaleString()} MB memory recommended` : ""}
        </div>
      </div>
      {#if pack.source}
        <button onclick={check} disabled={checking}>
          {#if checking}<Icon name="spinner" size={15} />{:else}<Icon name="refresh" size={15} />{/if} Check for updates
        </button>
      {/if}
      <button onclick={fromFile} disabled={previewing}><Icon name="folder" size={15} /> Update from file…</button>
    </div>
    {#if pack.missing.length}
      <div class="missing">
        <Icon name="alert" size={16} />
        <div class="grow">
          <b>{pack.missing.length} mod{pack.missing.length === 1 ? " is" : "s are"} still missing.</b>
          {hasKey ? "Cinder can fetch what CurseForge lets apps download; add the rest in the Content tab." : CURSEFORGE_READY
              ? "They come from CurseForge, which needs an API key. The game probably won't start without them."
              : "They come from CurseForge, which Cinder can't download from yet. Open each one's page below, download it there and add it in the Content tab. The game probably won't start without them."}
          <details>
            <summary class="small">Which mods</summary>
            <ul class="small">{#each pack.missing as m}<li><button class="link" onclick={() => api.openUrl(m.page_url)}>{m.title}</button></li>{/each}</ul>
          </details>
        </div>
        {#if hasKey}
          <button class="primary" disabled={getting || running} onclick={getMissing}><Icon name={getting ? "spinner" : "download"} size={15} /> Get them</button>
        {:else if CURSEFORGE_READY}
          <button onclick={() => go({ name: "settings" })}>Add a key</button>
        {/if}
        <button class="ghost" disabled={getting} onclick={dismiss}>Dismiss</button>
      </div>
    {/if}
    {#if versions}
      <div class="versions">
        {#if upToDate}
          <span class="muted"><Icon name="check" size={14} /> Up to date.</span>
        {:else if latest}
          <span><b>{latest.version_number}</b> is available.</span>
          <button class="primary" disabled={previewing} onclick={() => plan(latest.id, null)}>
            {#if previewing}<Icon name="spinner" size={15} />{/if} See what changes
          </button>
        {/if}
        <select onchange={(e) => { const v = (e.target as HTMLSelectElement).value; if (v) plan(v, null); }} disabled={previewing}>
          <option value="">Other version…</option>
          {#each versions as v (v.id)}
            <option value={v.id}>{v.version_number}{v.id === pack.source?.version_id ? " (installed)" : ""} · {v.game_versions[0] ?? ""}</option>
          {/each}
        </select>
      </div>
    {/if}
  </section>
{/if}

{#snippet planView(p: UpdatePlan)}
  <Modal title="Update {pack?.name} to {p.to_version}" width={620} onclose={() => (preview = null)}>
    <div class="plan">
      {#if p.game_version}<p><b>Minecraft</b> {p.game_version[0]} → {p.game_version[1]}</p>{/if}
      {#if p.loader}<p><b>Loader</b> {loader(p.loader[0])} → {loader(p.loader[1])}</p>{/if}
      {#each [["Added", p.added], ["Updated", p.updated], ["Removed", p.removed], ["Pack configs updated", p.configs_written]] as [label, list]}
        {#if (list as string[]).length}
          <details>
            <summary><b>{label}</b> <span class="muted">({(list as string[]).length})</span></summary>
            <ul class="mono small">{#each list as string[] as f}<li>{f}</li>{/each}</ul>
          </details>
        {/if}
      {/each}
      {#if p.configs_kept.length || p.kept_changed.length}
        <div class="keep">
          <Icon name="shield" size={16} />
          <div>
            Your changes are kept:
            {#if p.configs_kept.length}{p.configs_kept.length} config file{p.configs_kept.length === 1 ? "" : "s"} you edited{/if}{p.configs_kept.length && p.kept_changed.length ? ", and " : ""}{#if p.kept_changed.length}{p.kept_changed.length} file{p.kept_changed.length === 1 ? "" : "s"} you changed that the new version drops{/if}.
            <details>
              <summary class="small">Which files</summary>
              <ul class="mono small">{#each [...p.configs_kept, ...p.kept_changed] as f}<li>{f}</li>{/each}</ul>
            </details>
          </div>
        </div>
      {/if}
      {#if !p.added.length && !p.updated.length && !p.removed.length && !p.configs_written.length && !p.game_version && !p.loader}
        <p class="muted">Nothing to change: everything already matches this version.</p>
      {/if}
      {#if p.foreign_hosts.length}<p class="muted small">Some files come from: {p.foreign_hosts.join(", ")}.</p>{/if}
      {#if p.manual.length}
        <p class="muted small">{p.manual.length} file(s) must be downloaded from the CurseForge website afterwards: {p.manual.map((m) => m.title).join(", ")}.</p>
      {/if}
      <p class="muted small">Mods, worlds and settings you added yourself are never touched. New files download first; nothing changes if a download fails.</p>
      <div class="row end">
        <button onclick={() => (preview = null)}>Cancel</button>
        <button class="primary" disabled={applying || running} onclick={apply} title={running ? "Close the game first" : ""}>
          {#if applying}<Icon name="spinner" size={15} />{/if} Update
        </button>
      </div>
    </div>
  </Modal>
{/snippet}

{#if preview}
  {@render planView(preview.plan)}
{/if}

<style>
  .pad {
    padding: 14px 16px;
  }
  .missing {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin-top: 12px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, #f5a524 12%, transparent);
  }
  .missing ul {
    max-height: 220px;
    overflow-y: auto;
    margin: 6px 0 0;
    padding-left: 18px;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
  }
  .pack {
    margin-top: 14px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .grow {
    flex: 1;
  }
  .versions {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-top: 10px;
    padding-top: 10px;
    border-top: 1px solid var(--border);
  }
  .versions select {
    margin-left: auto;
  }
  .plan {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .plan p {
    margin: 0;
  }
  .plan ul {
    margin: 4px 0 0;
    padding-left: 18px;
    max-height: 180px;
    overflow: auto;
  }
  .keep {
    display: flex;
    gap: 8px;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--accent) 10%, transparent);
  }
  .end {
    justify-content: flex-end;
  }
</style>
