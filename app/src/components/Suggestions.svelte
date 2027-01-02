<script lang="ts">
  // "Goes well with your mods": mods that share popular packs with what's installed.
  import { untrack } from "svelte";
  import Icon from "./Icon.svelte";
  import InstallDialog from "./InstallDialog.svelte";
  import { api, errorText, type InstalledItem, type Suggestion, type Suggestions } from "../lib/api";
  import { toast } from "../lib/store.svelte";

  let { id, name, items }: { id: string; name: string; items: InstalledItem[] } = $props();

  const FEW = 6;
  const HIDDEN = "suggestions-hidden";
  let hidden = $state(localStorage.getItem(HIDDEN) === "1");
  let result = $state<Suggestions | null>(null);
  let loading = $state(false);
  let error = $state<string | null>(null);
  let all = $state(false);
  let busy = $state(new Set<string>());
  let installer: InstallDialog;

  // Only ask again when the mods themselves change.
  const mods = $derived(
    items
      .filter((i) => i.kind === "mod" && i.source?.provider === "modrinth")
      .map((i) => `${i.source!.project_id}${i.enabled}`)
      .sort()
      .join(),
  );
  let seq = 0;
  async function load() {
    const mine = ++seq;
    loading = true;
    error = null;
    try {
      const r = await api.contentSuggest(id);
      if (mine === seq) result = r;
    } catch (e) {
      if (mine === seq) error = errorText(e);
    } finally {
      if (mine === seq) loading = false;
    }
  }
  $effect(() => {
    void id;
    untrack(() => {
      result = null;
      all = false;
    });
  });
  $effect(() => {
    void [id, mods];
    if (hidden) return;
    untrack(load);
  });

  function toggle() {
    hidden = !hidden;
    localStorage.setItem(HIDDEN, hidden ? "1" : "0");
  }
  async function install(s: Suggestion) {
    busy = new Set(busy).add(s.id);
    await installer.install({ id, name }, { provider: "modrinth", kind: "mod", project: s.id, title: s.title, version: null });
    const next = new Set(busy);
    next.delete(s.id);
    busy = next;
  }
  const openPage = (s: Suggestion) => api.openUrl(s.page_url).catch((e) => toast(errorText(e), "error"));
  const shown = $derived(result?.mods.slice(0, all ? undefined : FEW) ?? []);
</script>

<div class="suggest">
  <header>
    <div>
      <h4>Goes well with your mods</h4>
      {#if !hidden && result?.mods.length}<p class="muted small">Based on what {result.packs} popular Modrinth packs combine. A good sign, not a guarantee.</p>{/if}
    </div>
    <button class="ghost sm" onclick={toggle} aria-expanded={!hidden}>{hidden ? "Show" : "Hide"}</button>
  </header>
  {#if !hidden}
    {#if error}
      <p class="muted small">Couldn't get suggestions: {error} <button class="ghost sm" onclick={load}>Try again</button></p>
    {:else if !result}
      <p class="muted small"><Icon name="spinner" size={14} /> Reading what popular packs contain…</p>
    {:else if result.mods.length}
      <div class={["grid", { loading }]}>
        {#each shown as s (s.id)}
          <div class="card one">
            <button class="open" onclick={() => openPage(s)} title="Open {s.title} on Modrinth">
              {#if s.icon_url}<img src={s.icon_url} alt="" loading="lazy" />{:else}<div class="noicon"><Icon name="cube" size={18} /></div>{/if}
              <div class="info">
                <b>{s.title}</b>
                <div class="desc" title={s.description}>{s.description}</div>
                <div class="why" title="In {s.both} packs with {s.with}. {s.packs} of all {result.packs} packs have it.">In {s.both} packs with {s.with}</div>
              </div>
            </button>
            <button class="sm" disabled={busy.has(s.id)} onclick={() => install(s)} aria-label="Install {s.title}">
              {#if busy.has(s.id)}<Icon name="spinner" size={14} />{:else}<Icon name="plus" size={14} />{/if} Install
            </button>
          </div>
        {/each}
      </div>
      {#if result.mods.length > FEW}<button class="ghost sm" onclick={() => (all = !all)}>{all ? "Show fewer" : `Show ${result.mods.length - FEW} more`}</button>{/if}
    {:else if !mods}
      <p class="muted small">Install a mod from Modrinth and suggestions show up here.</p>
    {:else if !result.packs}
      <p class="muted small">There aren't enough popular packs for this Minecraft version and loader yet.</p>
    {:else}
      <p class="muted small">{result.known ? "No suggestions: you already have what popular packs add to these mods." : "No popular pack uses these mods, so there's nothing to compare."}</p>
    {/if}
  {/if}
</div>

<InstallDialog bind:this={installer} />

<style>
  .suggest {
    margin-top: 14px;
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 8px;
  }
  h4 {
    margin: 0;
    font-size: 14px;
  }
  p {
    margin: 2px 0 0;
  }
  .small {
    font-size: 12px;
  }
  .sm {
    padding: 4px 10px;
    font-size: 13px;
    flex-shrink: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(380px, 1fr));
    gap: 8px;
    margin-bottom: 6px;
    transition: opacity 0.15s;
  }
  .grid.loading {
    opacity: 0.6;
  }
  .one {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px;
    min-width: 0;
  }
  .open {
    all: unset;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: 10px;
    flex: 1;
    min-width: 0;
    border-radius: var(--radius-sm);
  }
  .open:focus-visible {
    outline: 2px solid var(--accent);
  }
  img,
  .noicon {
    width: 40px;
    height: 40px;
    flex-shrink: 0;
    border-radius: var(--radius-sm);
    background: var(--surface-2);
    object-fit: cover;
  }
  .noicon {
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }
  .info {
    min-width: 0;
  }
  .info > * {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .desc {
    font-size: 12px;
    color: var(--text-dim);
  }
  .why {
    font-size: 12px;
    color: var(--accent);
  }
</style>
