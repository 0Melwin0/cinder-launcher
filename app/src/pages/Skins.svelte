<script lang="ts">
  // Skins and capes: try them on in 3D, then wear them.
  import { untrack } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "../components/Icon.svelte";
  import Modal from "../components/Modal.svelte";
  import SkinPreview from "../components/SkinPreview.svelte";
  import SkinViewer from "../components/SkinViewer.svelte";
  import { api, errorText, type SavedSkin, type SkinVariant, type Wardrobe } from "../lib/api";
  import { app, go, toast } from "../lib/store.svelte";

  let account = $state<string | null>(untrack(() => app.accounts.default_id ?? app.accounts.accounts[0]?.id ?? null));
  let wardrobe = $state<Wardrobe | null>(null);
  let accountError = $state("");
  let library = $state<SavedSkin[] | null>(null);
  let picked = $state<string | null>(null);
  let pickedCape = $state<string | null>(null);
  let showBack = $state(false);
  let busy = $state(false);
  let removing = $state<SavedSkin | null>(null);
  let capeImages = $state<Record<string, string>>({});

  const wornSkin = $derived(wardrobe?.skins.find((s) => s.state === "ACTIVE") ?? null);
  const wornCape = $derived(wardrobe?.capes.find((c) => c.state === "ACTIVE")?.id ?? null);
  const wornId = $derived(library?.find((s) => wornSkin && s.texture === wornSkin.url)?.id ?? null);
  const skin = $derived(library?.find((s) => s.id === picked) ?? null);
  const skinChanged = $derived(!!skin && (skin.id !== wornId || skin.variant !== wornSkin?.variant));
  const capeChanged = $derived(!!wardrobe && pickedCape !== wornCape);
  const canWear = $derived(!!wardrobe && !busy && (skinChanged || capeChanged));

  async function loadLibrary() {
    library = await api.skins();
    if (!library.some((s) => s.id === picked)) picked = wornId ?? library[0]?.id ?? null;
  }
  async function loadAccount(id: string) {
    wardrobe = null;
    accountError = "";
    try {
      const w = await api.wardrobe(id);
      if (account !== id) return;
      wardrobe = w;
      pickedCape = wornCape;
      await loadLibrary();
      if (wornId) picked = wornId;
      for (const c of w.capes) if (!capeImages[c.id]) api.skinTexture(c.url).then((i) => (capeImages[c.id] = i)).catch(() => {});
    } catch (e) {
      if (account === id) accountError = errorText(e);
    }
  }
  loadLibrary().catch((e) => toast(errorText(e), "error"));
  // Accounts can arrive after the page opens.
  $effect(() => {
    if (!app.accounts.accounts.some((a) => a.id === account)) account = app.accounts.default_id ?? app.accounts.accounts[0]?.id ?? null;
  });
  $effect(() => {
    const id = account;
    if (id) untrack(() => loadAccount(id));
  });

  async function run(f: () => Promise<void>) {
    busy = true;
    try {
      await f();
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      busy = false;
    }
  }
  const wear = () =>
    run(async () => {
      try {
        if (skinChanged && skin) wardrobe = await api.wearSkin(account!, skin.id);
        if (capeChanged) wardrobe = await api.setCape(account!, pickedCape);
      } finally {
        // The skin may have changed even if the cape didn't.
        await loadLibrary();
      }
      toast("Saved to your account. It shows in game the next time you join a world.", "success");
    });
  const reset = () =>
    run(async () => {
      const kept = !!wornId;
      wardrobe = await api.resetSkin(account!);
      await loadLibrary();
      if (wornId) picked = wornId;
      toast(kept ? "Back to the default skin. Your old one is still in the library." : "Back to the default skin.", "success");
    });
  async function add() {
    const paths = await open({ multiple: true, filters: [{ name: "Skin (64×64 PNG)", extensions: ["png"] }] });
    if (!paths?.length) return;
    await run(async () => {
      const id = await api.addSkins(paths);
      if (id) pick(id);
    });
    await loadLibrary();
  }
  function pick(id: string) {
    picked = id;
    showBack = false;
  }
  const edit = (id: string, change: { name?: string; variant?: SkinVariant }) =>
    run(async () => {
      await api.updateSkin(id, change);
      await loadLibrary();
    });
  const remove = (s: SavedSkin) =>
    run(async () => {
      await api.removeSkin(s.id);
      removing = null;
      await loadLibrary();
    });
</script>

<div class="page">
  <div class="head">
    <h1>Skins & capes</h1>
    {#if app.accounts.accounts.length > 1}
      <select bind:value={account} disabled={busy} aria-label="Account">
        {#each app.accounts.accounts as a (a.id)}<option value={a.id}>{a.name}</option>{/each}
      </select>
    {/if}
  </div>

  <div class="layout">
    <div class="card stage">
      <div class="view">
        {#if skin}<SkinViewer skin={skin.image} slim={skin.variant === "slim"} cape={pickedCape ? (capeImages[pickedCape] ?? null) : null} back={showBack} />
        {:else if library}<p class="muted none">Add a skin to see it here.</p>{/if}
      </div>
      {#if skin}
        {#key skin.id}
          <input class="name" value={skin.name} maxlength="60" aria-label="Skin name" disabled={busy} onchange={(e) => edit(skin!.id, { name: e.currentTarget.value })} />
        {/key}
        <div class="seg arms" role="group" aria-label="Arm width">
          {#each ["classic", "slim"] as const as v}
            <button class={[{ on: skin.variant === v }]} disabled={busy} onclick={() => skin!.variant !== v && edit(skin!.id, { variant: v })}>{v === "slim" ? "Slim arms" : "Classic arms"}</button>
          {/each}
        </div>
      {/if}
      {#if wardrobe}
        <button class="primary wear" disabled={!canWear} onclick={wear}>
          <Icon name={busy ? "spinner" : "check"} size={16} /> {skinChanged || capeChanged ? "Wear this" : "Wearing this"}
        </button>
        <button class="ghost sm" disabled={busy} onclick={reset}>Reset to the default skin</button>
      {:else if accountError}
        <p class="err small">{accountError}</p>
        <button class="sm" onclick={() => loadAccount(account!)}>Try again</button>
      {:else if account}
        <p class="muted small"><Icon name="spinner" size={14} /> Loading your account…</p>
      {:else}
        <p class="muted small">Sign in to wear skins. You can already collect and try them here.</p>
        <button class="sm" onclick={() => go({ name: "accounts" })}>Go to Accounts</button>
      {/if}
    </div>

    <div class="side">
      <section class="card pad">
        <div class="bar"><h3>Your skins{library?.length ? ` (${library.length})` : ""}</h3><button class="sm" disabled={busy} onclick={add}><Icon name="plus" size={14} /> Add skins…</button></div>
        {#if library?.length}
          <div class="grid">
            {#each library as s (s.id)}
              <div class={["item", { sel: picked === s.id }]}>
                <button class="pick" onclick={() => pick(s.id)} aria-pressed={picked === s.id} title={s.name}>
                  <SkinPreview url={s.image} slim={s.variant === "slim"} scale={3} />
                  <span class="label">{s.name}</span>
                </button>
                {#if s.id === wornId}<span class="tag">Wearing</span>
                {:else}<button class="ghost icon sm del" disabled={busy} onclick={() => (removing = s)} aria-label="Remove {s.name}"><Icon name="trash" size={13} /></button>{/if}
              </div>
            {/each}
          </div>
        {:else if library}
          <p class="muted">No saved skins yet. Add a skin picture (a 64×64 PNG){account ? "" : ", or sign in to save the one you wear"}.</p>
        {/if}
        <p class="muted small">Skins you wear are saved here automatically, so you can always go back to an old one.</p>
      </section>

      <section class="card pad">
        <h3>Capes</h3>
        {#if wardrobe?.capes.length}
          <div class="capes">
            <button class={["cape", { sel: !pickedCape }]} disabled={busy} onclick={() => (pickedCape = null)}><span class="nocape">None</span><span class="label">No cape</span></button>
            {#each wardrobe.capes as c (c.id)}
              <button class={["cape", { sel: pickedCape === c.id }]} disabled={busy} title={c.alias ?? ""} onclick={() => ((pickedCape = c.id), (showBack = true))}>
                <span class="capeimg" style={capeImages[c.id] ? `background-image:url('${capeImages[c.id]}')` : ""}></span>
                <span class="label">{c.alias ?? "Cape"}</span>
              </button>
            {/each}
          </div>
        {:else}
          <p class="muted small">{wardrobe ? "This account has no capes. Mojang gives them out at events and for special offers." : "Your capes show up here when you're signed in."}</p>
        {/if}
      </section>
    </div>
  </div>
</div>

{#if removing}
  <Modal title="Remove this skin?" onclose={() => (removing = null)} width={400}>
    <p>“{removing.name}” is deleted from your library. This can't be undone.</p>
    <div class="actions">
      <button class="ghost" onclick={() => (removing = null)}>Cancel</button>
      <button class="danger" disabled={busy} onclick={() => remove(removing!)}>Remove</button>
    </div>
  </Modal>
{/if}

<style>
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 16px;
  }
  h1 {
    margin: 0;
    font-size: 22px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .layout {
    display: grid;
    grid-template-columns: 300px minmax(0, 1fr);
    gap: 16px;
    align-items: start;
  }
  .stage {
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 10px;
    padding: 14px;
    text-align: center;
  }
  .stage p {
    margin: 0;
  }
  .view {
    width: 100%;
    height: clamp(260px, 52vh, 460px);
    border-radius: var(--radius);
    background: radial-gradient(ellipse at 50% 60%, var(--surface-3), var(--surface-0));
  }
  .view .none {
    display: grid;
    place-items: center;
    height: 100%;
  }
  .name {
    width: 100%;
    text-align: center;
    font-weight: 650;
  }
  .arms,
  .wear {
    width: 100%;
  }
  .arms button {
    flex: 1;
    justify-content: center;
    text-align: center;
  }
  .wear {
    justify-content: center;
  }
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }
  .side {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }
  .pad {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 16px 18px;
  }
  .pad p {
    margin: 0;
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(104px, 1fr));
    gap: 10px;
  }
  .item {
    position: relative;
  }
  .pick,
  .cape {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: auto;
    padding: 12px 8px 8px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-0);
  }
  .sel .pick,
  .cape.sel {
    border-color: var(--accent);
    background: var(--accent-soft);
  }
  .label {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
  }
  .tag {
    position: absolute;
    top: 6px;
    left: 6px;
    padding: 1px 6px;
    border-radius: 6px;
    background: var(--accent);
    color: var(--accent-ink);
    font-size: 10px;
    font-weight: 650;
    pointer-events: none;
  }
  .del {
    position: absolute;
    top: 4px;
    right: 4px;
    opacity: 0;
  }
  .item:hover .del,
  .del:focus-visible {
    opacity: 1;
  }
  .capes {
    display: flex;
    flex-wrap: wrap;
    gap: 10px;
  }
  .cape {
    width: 92px;
  }
  /* Outside of the cape: 10×16 pixels at (1, 1) of a 64×32 texture. */
  .capeimg {
    width: 40px;
    height: 64px;
    image-rendering: pixelated;
    background-size: 256px 128px;
    background-position: -4px -4px;
    background-repeat: no-repeat;
  }
  .nocape {
    display: grid;
    place-items: center;
    height: 64px;
    color: var(--text-dim);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
  .err {
    color: var(--danger);
  }
</style>
