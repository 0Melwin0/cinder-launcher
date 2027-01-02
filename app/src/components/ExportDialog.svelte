<script lang="ts">
  import { untrack } from "svelte";
  import { save } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, CURSEFORGE_READY, errorText, type ExportReport, type PackFormat } from "../lib/api";
  import { bytes } from "../lib/format";

  let { id, name: instName, onclose }: { id: string; name: string; onclose: () => void } = $props();

  // Bundled by default: what makes a pack feel like the author's setup.
  const DEFAULT_ON = new Set(["config", "defaultconfigs", "kubejs", "options.txt", "scripts"]);
  // Never offered: player data and things the launcher or game regenerates.
  const HIDDEN = new Set(["saves", "logs", "crash-reports", "screenshots", "mods", "resourcepacks", "shaderpacks", "natives", "servers.dat", "servers.dat_old", "usercache.json", "usernamecache.json"]);

  let format = $state<PackFormat>("modrinth");
  let name = $state(untrack(() => instName));
  let version = $state("1.0.0");
  let author = $state("");
  let summary = $state("");
  let entries = $state<{ name: string; dir: boolean; on: boolean }[]>([]);
  let busy = $state(false);
  let error = $state<string | null>(null);
  let report = $state<ExportReport | null>(null);

  $effect(() => {
    api.gameEntries(id).then((list) => {
      entries = list.filter((e) => !HIDDEN.has(e.name)).map((e) => ({ ...e, on: DEFAULT_ON.has(e.name) }));
    }, (e) => (error = errorText(e)));
  });

  async function run() {
    const ext = format === "modrinth" ? "mrpack" : "zip";
    busy = true;
    error = null;
    try {
      const dest = await save({ defaultPath: `${name}-${version}`.replace(/[\\/:*?"<>|]/g, "_") + `.${ext}`, filters: [{ name: "Modpack", extensions: [ext] }] });
      if (!dest) return;
      report = await api.packExport(id, { format, name, version, author, summary, include: entries.filter((e) => e.on).map((e) => e.name) }, dest);
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

<Modal title="Export as modpack" width={560} {onclose}>
  {#if report}
    <div class="col">
      <p><Icon name="check" size={16} /> Saved <span class="mono small">{report.path}</span> ({bytes(report.size)}).</p>
      <p class="muted small">
        {report.linked} file{report.linked === 1 ? "" : "s"} linked to {format === "modrinth" ? "Modrinth" : "CurseForge"} (downloaded by whoever installs the pack).
      </p>
      {#if report.bundled.length}
        <p class="muted small">
          Bundled inside the pack because {format === "modrinth" ? "Modrinth" : "CurseForge"} doesn't know them: {report.bundled.join(", ")}. Check that
          their licences allow sharing before you publish the pack.
        </p>
      {/if}
      {#if report.left_out.length}<p class="muted small">Disabled, so left out: {report.left_out.join(", ")}.</p>{/if}
      <div class="row end"><button class="primary" onclick={onclose}>Done</button></div>
    </div>
  {:else}
    <div class="col">
      <div class="seg">
        <button class={[{ on: format === "modrinth" }]} onclick={() => (format = "modrinth")}>Modrinth (.mrpack)</button>
        <button class={[{ on: format === "curseforge" }]} disabled={!CURSEFORGE_READY} onclick={() => (format = "curseforge")}>CurseForge (.zip){#if !CURSEFORGE_READY}<span class="soon">Coming soon</span>{/if}</button>
      </div>
      <div class="cols">
        <label class="field"><span>Name</span><input bind:value={name} /></label>
        <label class="field"><span>Version</span><input bind:value={version} /></label>
      </div>
      {#if format === "curseforge"}
        <label class="field"><span>Author</span><input bind:value={author} /></label>
      {:else}
        <label class="field"><span>Summary</span><input bind:value={summary} placeholder="Optional" /></label>
      {/if}
      <div class="field">
        <span>Also include</span>
        <div class="entries">
          {#each entries as e (e.name)}
            <label class="check"><input type="checkbox" bind:checked={e.on} /> <Icon name={e.dir ? "folder" : "list"} size={13} /> {e.name}</label>
          {:else}
            <span class="muted small">Nothing else in the game folder.</span>
          {/each}
        </div>
      </div>
      <p class="muted small">
        Mods, resource packs and shaders are linked to {format === "modrinth" ? "Modrinth" : "CurseForge"} when they came from there; others are bundled.
        Worlds, logs and your server list are never included.
      </p>
      {#if error}<p class="error">{error}</p>{/if}
      <div class="row end">
        <button onclick={onclose}>Cancel</button>
        <button class="primary" disabled={busy || !name.trim() || !version.trim()} onclick={run}>
          {#if busy}<Icon name="spinner" size={15} />{:else}<Icon name="upload" size={15} />{/if} Export…
        </button>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .col {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .col p {
    margin: 0;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .entries {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(160px, 1fr));
    gap: 4px 10px;
    max-height: 180px;
    overflow: auto;
    padding: 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
  }
  .check {
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 13px;
  }
  .end {
    justify-content: flex-end;
  }
</style>
