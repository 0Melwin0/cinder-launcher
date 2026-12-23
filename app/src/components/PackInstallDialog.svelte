<script lang="ts">
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type PackInfo, type PackPreview } from "../lib/api";
  import { go, toast, kickTasks } from "../lib/store.svelte";
  import { bytes, loaderName } from "../lib/format";

  /** `pending` resolves to the pack once it is downloaded (or read from disk). */
  let { pending, title, onclose }: { pending: Promise<PackPreview>; title: string; onclose: () => void } = $props();

  let preview = $state<PackPreview | null>(null);
  let error = $state<string | null>(null);
  let name = $state("");
  let busy = $state(false);

  $effect(() => {
    pending
      .then((p) => {
        preview = p;
        name = p.info.name;
      })
      .catch((e) => (error = errorText(e)));
  });

  const total = $derived(preview ? preview.info.files.reduce((n, f) => n + f.size, 0) : 0);

  async function install() {
    if (!preview) return;
    busy = true;
    try {
      const id = await api.packInstall(preview.path, preview.source, name.trim() || null);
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
        {i.version ? `Version ${i.version} · ` : ""}Minecraft {i.game_version}{i.loader ? ` · ${loaderName[i.loader.kind] ?? i.loader.kind} ${i.loader.version}` : ""}
        {i.author ? ` · by ${i.author}` : ""}
      </p>
      {#if i.summary}<p>{i.summary}</p>{/if}
      <p class="muted small">
        {i.files.length} file{i.files.length === 1 ? "" : "s"} to download ({bytes(total)}), {i.override_count} config and other file{i.override_count === 1 ? "" : "s"} included
        in the pack. It installs as a new instance; nothing else is touched.
      </p>
      <label class="field">
        <span>Instance name</span>
        <input bind:value={name} />
      </label>

      {#if i.foreign_hosts.length}
        <div class="warn">
          <Icon name="alert" size={16} />
          <span>Some files come from sites other than Modrinth and GitHub: <b>{i.foreign_hosts.join(", ")}</b>. Only install packs you trust.</span>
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
        <p class="muted small">Left out (server-only or unknown kind): {i.skipped.join(", ")}</p>
      {/if}

      <div class="row end">
        <button onclick={onclose}>Cancel</button>
        <button class="primary" disabled={busy} onclick={install}>
          {#if busy}<Icon name="spinner" size={15} />{:else}<Icon name="download" size={15} />{/if} Install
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
  .warn ul {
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
