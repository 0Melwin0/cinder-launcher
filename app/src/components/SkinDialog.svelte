<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import SkinPreview from "./SkinPreview.svelte";
  import { api, errorText, type SkinVariant, type Wardrobe } from "../lib/api";
  import { toast } from "../lib/store.svelte";

  let { id, name, onclose }: { id: string; name: string; onclose: () => void } = $props();

  let w = $state<Wardrobe | null>(null);
  let error = $state<string | null>(null);
  let busy = $state(false);
  let variant = $state<SkinVariant>("classic");

  const skin = $derived(w?.skins.find((s) => s.state === "ACTIVE") ?? null);
  const cape = $derived(w?.capes.find((c) => c.state === "ACTIVE") ?? null);

  $effect(() => {
    api
      .wardrobe(id)
      .then((r) => {
        w = r;
        variant = r.skins.find((s) => s.state === "ACTIVE")?.variant ?? "classic";
      })
      .catch((e) => (error = errorText(e)));
  });

  async function act(f: () => Promise<Wardrobe>, done: string) {
    busy = true;
    try {
      w = await f();
      toast(done, "success");
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      busy = false;
    }
  }
  async function upload() {
    const path = await open({ multiple: false, filters: [{ name: "Skin (64×64 PNG)", extensions: ["png"] }] });
    if (typeof path === "string") act(() => api.uploadSkin(id, path, variant), "Skin changed. It shows in game the next time you join a world.");
  }
  function changeModel(v: SkinVariant) {
    variant = v;
    if (skin && skin.variant !== v) act(() => api.setSkinUrl(id, skin.url, v), `Arm style set to ${v === "slim" ? "slim" : "classic"}.`);
  }
</script>

<Modal title="Skin & cape · {name}" width={600} {onclose}>
  {#if error}
    <p class="error">{error}</p>
    <p class="muted small">Skins can only be changed for accounts signed in with Microsoft that own Minecraft: Java Edition.</p>
  {:else if !w}
    <p class="muted"><Icon name="spinner" size={16} /> Loading…</p>
  {:else}
    <div class="wrap">
      <div class="preview">
        {#if skin}<SkinPreview url={skin.url} slim={skin.variant === "slim"} />{:else}<p class="muted">Default skin</p>{/if}
      </div>
      <div class="side">
        <div class="field">
          <span>Arms</span>
          <div class="seg">
            <button class={[{ on: variant === "classic" }]} disabled={busy} onclick={() => changeModel("classic")}>Classic (4 px)</button>
            <button class={[{ on: variant === "slim" }]} disabled={busy} onclick={() => changeModel("slim")}>Slim (3 px)</button>
          </div>
        </div>
        <div class="row">
          <button class="primary" disabled={busy} onclick={upload}><Icon name="upload" size={15} /> Upload skin…</button>
          <button disabled={busy} onclick={() => act(() => api.resetSkin(id), "Back to the default skin.")}>Reset to default</button>
        </div>
        <p class="muted small">A skin is a 64×64 PNG image. Changes apply to the account everywhere, not just this launcher.</p>

        <div class="field">
          <span>Cape</span>
          {#if w.capes.length}
            <div class="capes">
              <button class={["cape", { sel: !cape }]} disabled={busy} onclick={() => act(() => api.setCape(id, null), "Cape hidden.")}>
                <span class="none">None</span>
              </button>
              {#each w.capes as c (c.id)}
                <button class={["cape", { sel: cape?.id === c.id }]} disabled={busy} title={c.alias ?? ""} onclick={() => act(() => api.setCape(id, c.id), `Wearing ${c.alias ?? "cape"}.`)}>
                  <span class="capeimg" style="background-image:url('{c.url}')"></span>
                  <span class="small">{c.alias ?? "Cape"}</span>
                </button>
              {/each}
            </div>
          {:else}
            <p class="muted small">This account has no capes.</p>
          {/if}
        </div>
      </div>
    </div>
  {/if}
</Modal>

<style>
  .wrap {
    display: flex;
    gap: 20px;
  }
  .preview {
    display: grid;
    place-items: center;
    min-width: 140px;
    padding: 16px;
    border-radius: var(--radius);
    background: var(--surface-2);
  }
  .side {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .side p {
    margin: 0;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .capes {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .cape {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 6px;
    min-width: 64px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-1);
  }
  .cape.sel {
    border-color: var(--accent);
  }
  /* Front of the cape: 10×16 pixels at (1, 1) of a 64×32 texture. */
  .capeimg {
    width: 30px;
    height: 48px;
    image-rendering: pixelated;
    background-size: 192px 96px;
    background-position: -3px -3px;
    background-repeat: no-repeat;
  }
  .none {
    height: 48px;
    display: grid;
    place-items: center;
    font-size: 12px;
  }
</style>
