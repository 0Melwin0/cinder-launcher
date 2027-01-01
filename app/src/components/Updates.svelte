<script lang="ts">
  // Settings card: look for a new Cinder, now or by itself.
  import Icon from "./Icon.svelte";
  import { api, errorText } from "../lib/api";
  import { app } from "../lib/store.svelte";

  let { auto = $bindable() }: { auto: boolean } = $props();
  let supported = $state<boolean | null>(null);
  let checking = $state(false);
  let result = $state<{ text: string; bad?: boolean } | null>(null);
  api.updateSupported().then((s) => (supported = s)).catch(() => {});

  async function check() {
    checking = true;
    result = null;
    try {
      app.update = await api.updateCheck();
      if (app.update) app.updateOpen = true;
      else result = { text: "You have the newest version." };
    } catch (e) {
      result = { text: errorText(e), bad: true };
    } finally {
      checking = false;
    }
  }
</script>

<section class="card pad">
  <h3>Updates</h3>
  {#if supported === false}
    <p class="muted small">This copy of Cinder was built from source, so it doesn't update itself.</p>
  {:else}
    <label class="check"><input type="checkbox" bind:checked={auto} /> Look for updates automatically</label>
    <p class="muted small">Cinder asks GitHub for the newest version when it starts and every few hours. Nothing installs until you say so.</p>
    <div class="row-start">
      <button class="sm" disabled={checking || !supported} onclick={check}><Icon name={checking ? "spinner" : "refresh"} size={13} /> Check now</button>
      {#if result}<span class={["small", result.bad ? "error" : "muted"]}>{result.text}</span>{/if}
    </div>
  {/if}
</section>

<style>
  .pad {
    padding: 16px 18px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 14px;
  }
  p {
    margin: 6px 0 0;
  }
  .row-start {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 10px;
  }
</style>
