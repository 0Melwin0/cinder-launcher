<script lang="ts">
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, CURSEFORGE_READY, errorText, type PackInfo, type PackPreview } from "../lib/api";
  import { app, go, toast, kickTasks } from "../lib/store.svelte";
  import { bytes, loaderName } from "../lib/format";

  /** `pending` resolves to the pack once it is downloaded (or read from disk). */
  let { pending, title, onclose }: { pending: Promise<PackPreview>; title: string; onclose: () => void } = $props();

  let preview = $state<PackPreview | null>(null);
  let error = $state<string | null>(null);
  let name = $state("");
  let busy = $state(false);
  // Maximum memory in MB; starts at what the pack recommends, empty = default.
  let memory = $state<number | null>(null);
  const tooMuch = $derived(!!preview && !!memory && memory > preview.system_memory_mb * 0.75);
  const gb = (mb: number) => `${(mb / 1024).toFixed(1).replace(/\.0$/, "")} GB`;
  const formatName = { modrinth: "Modrinth pack", curseforge: "CurseForge pack", prism: "Prism Launcher instance" };

  $effect(() => {
    pending
      .then((p) => {
        preview = p;
        name = p.info.name;
        memory = p.info.memory_mb;
      })
      .catch((e) => (error = errorText(e)));
  });

  const total = $derived(preview ? preview.info.files.reduce((n, f) => n + f.size, 0) : 0);

  async function install() {
    if (!preview) return;
    busy = true;
    try {
      const id = await api.packInstall(preview.path, preview.source, name.trim() || null, memory || null);
      kickTasks();
      toast(`Installing ${name || preview.info.name}. Progress is in Downloads.`);
      onclose();
      go({ name: "instance", id });
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#snippet details(i: PackInfo)}
    <div class="pack">
      <p class="muted">
        {formatName[i.format]} · {i.version ? `Version ${i.version} · ` : ""}Minecraft {i.game_version}{i.loader ? ` · ${loaderName[i.loader.kind] ?? i.loader.kind} ${i.loader.version}` : ""}
        {i.author ? ` · by ${i.author}` : ""}
      </p>
      {#if i.summary}<p>{i.summary}</p>{/if}
      <p class="muted small">
        {i.files.length ? `${i.files.length} file${i.files.length === 1 ? "" : "s"} to download${total ? ` (${bytes(total)})` : ""}, ` : ""}{i.override_count} file{i.override_count === 1 ? "" : "s"} included
        in the pack (settings, worlds, bundled mods). It installs as a new instance; nothing else is touched.
      </p>
      <label class="field">
        <span>Instance name</span>
        <input bind:value={name} />
      </label>
      <label class="field">
        <span>Maximum memory (MB)</span>
        <div class="mem">
          <input type="number" min="512" max="65536" step="256" bind:value={memory} placeholder="Default ({app.settings?.default_max_memory_mb})" />
          {#if i.memory_mb}
            <span class="rec"><Icon name="check" size={14} /> The pack recommends <b>{i.memory_mb.toLocaleString()} MB</b> ({gb(i.memory_mb)})</span>
            {#if memory !== i.memory_mb}<button class="sm" onclick={() => (memory = i.memory_mb)}>Use it</button>{/if}
          {:else}
            <span class="muted small">The pack doesn't recommend an amount.</span>
          {/if}
        </div>
      </label>
      {#if tooMuch}
        <div class="warn">
          <Icon name="alert" size={16} />
          <span>This computer has {gb(preview!.system_memory_mb)} of memory. Giving the game {gb(memory!)} leaves little for everything else and can make it slower.</span>
        </div>
      {/if}
      {#if i.jvm_args}<p class="muted small">Java arguments kept from the export: <span class="mono">{i.jvm_args}</span></p>{/if}

      {#if i.foreign_hosts.length}
        <div class="warn">
          <Icon name="alert" size={16} />
          <span>Some files come from sites other than Modrinth and GitHub: <b>{i.foreign_hosts.join(", ")}</b>. Only install packs you trust.</span>
        </div>
      {/if}
      {#if i.unresolved.length}
        <div class="warn">
          <Icon name="alert" size={16} />
          <div>
            <span>
              <b>{i.unresolved.length} mod{i.unresolved.length === 1 ? "" : "s"} can't be downloaded yet.</b> {#if CURSEFORGE_READY}CurseForge packs only list their mods by number, and
                looking those up needs a CurseForge API key. You can import the rest now and get {i.unresolved.length === 1 ? "it" : "them"} with one click once your key works. Until
                then the game probably won't start.{:else}CurseForge support is coming soon. You can import the rest now, then download
                {i.unresolved.length === 1 ? "it" : "them"} from the CurseForge website and add {i.unresolved.length === 1 ? "it" : "them"} in the instance's Content tab. Until then the game
                probably won't start.{/if}
            </span>
            <details>
              <summary class="small">Which mods</summary>
              <ul>{#each i.unresolved as m}<li><button class="link" onclick={() => api.openUrl(m.page_url)}>{m.title}</button></li>{/each}</ul>
            </details>
          </div>
        </div>
      {/if}
      {#if i.manual.length}
        <div class="warn">
          <Icon name="alert" size={16} />
          <div>
            <span>
              {i.manual.length} file{i.manual.length === 1 ? "" : "s"} can only be downloaded from the CurseForge website. Install the pack, then
              download {i.manual.length === 1 ? "it" : "them"} and add {i.manual.length === 1 ? "it" : "them"} in the instance's Content tab:
            </span>
            <ul>
              {#each i.manual as m}
                <li><button class="link" onclick={() => api.openUrl(m.page_url)}>{m.title}</button> <span class="muted mono">{m.filename}</span></li>
              {/each}
            </ul>
          </div>
        </div>
      {/if}
      {#if i.skipped.length}
        <p class="muted small">Left out: {i.skipped.join(", ")}</p>
      {/if}

      <div class="row end">
        <button onclick={onclose}>Cancel</button>
        <button class="primary" disabled={busy} onclick={install}>
          {#if busy}<Icon name="spinner" size={15} />{:else}<Icon name="download" size={15} />{/if} {i.unresolved.length ? "Import without them" : "Install"}
        </button>
      </div>
    </div>
{/snippet}

<Modal title={preview ? `Install ${preview.info.name}` : title} width={580} {onclose}>
  {#if error}
    <p class="error">{error}</p>
    <div class="row end"><button onclick={onclose}>Close</button></div>
  {:else if !preview}
    <p class="muted"><Icon name="spinner" size={16} /> Getting the pack ready…</p>
  {:else}
    {@render details(preview.info)}
  {/if}
</Modal>

<style>
  .pack {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .pack p {
    margin: 0;
  }
  .warn {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, #f5a524 12%, transparent);
  }
  .mem {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-wrap: wrap;
  }
  .mem input {
    width: 150px;
  }
  .rec {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--accent);
    font-size: 13px;
  }
  .warn ul {
    max-height: 180px;
    overflow-y: auto;
    margin: 6px 0 0;
    padding-left: 18px;
  }
  .link {
    background: none;
    border: none;
    padding: 0;
    color: var(--accent);
    cursor: pointer;
  }
  .end {
    justify-content: flex-end;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
</style>
