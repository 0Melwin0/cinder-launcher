<script lang="ts">
  import Icon from "./Icon.svelte";
  import { api, errorText, type BedrockEdition } from "../lib/api";
  import { app, toast } from "../lib/store.svelte";

  /** Say so when Bedrock isn't installed, instead of showing nothing. */
  let { hint = false }: { hint?: boolean } = $props();
  let starting = $state<BedrockEdition | null>(null);

  async function launch(edition: BedrockEdition) {
    starting = edition;
    try {
      await api.bedrock.launch(edition);
      // The game takes a moment to show its window.
      await new Promise((r) => setTimeout(r, 4000));
    } catch (e) {
      toast(errorText(e), "error", 9000);
    }
    starting = null;
  }
</script>

{#if app.bedrock?.length}
  <div class="cards">
    {#each app.bedrock as b (b.edition)}
      <div class="bedrock">
        <span class="art"><Icon name="gem" size={22} /></span>
        <div class="text"><b>Minecraft Bedrock{b.edition === "preview" ? " Preview" : ""}</b><span class="muted">{b.version} · Installed from Microsoft Store</span></div>
        <button class="primary" disabled={!!starting} onclick={() => launch(b.edition)}>
          {#if starting === b.edition}<Icon name="spinner" size={15} /> Starting{:else}<Icon name="play" size={15} fill /> Play{/if}
        </button>
      </div>
    {/each}
  </div>
{:else if hint && app.bedrock}
  <p class="muted small">Minecraft Bedrock isn't installed. <button class="link" onclick={() => api.openUrl("https://www.minecraft.net/download")}>Get it from Minecraft's website</button> and it appears here.</p>
{/if}

<style>
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
    gap: 10px;
    margin-bottom: 26px;
  }
  .bedrock {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 14px 16px;
    border-radius: var(--radius);
    background: var(--surface-1);
    border: 1px solid var(--border);
  }
  .art {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border-radius: 12px;
    color: #5ad1a4;
    background: rgba(90, 209, 164, 0.14);
  }
  .text {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .text span,
  .small {
    font-size: 12px;
  }
  p {
    margin: 18px 0 0;
  }
  .link {
    font-size: inherit;
    vertical-align: baseline;
  }
</style>
