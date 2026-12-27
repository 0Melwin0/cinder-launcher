<script lang="ts">
  import Icon from "./Icon.svelte";
  import { api, errorText, type GeyserSupport, type ServerDetails } from "../lib/api";
  import { app, kickTasks, toast } from "../lib/store.svelte";

  let { id, d, copy }: { id: string; d: ServerDetails; copy: (text: string) => void } = $props();
  const phase = $derived(app.serverStates[id]?.phase ?? null);
  const on = $derived(d.bedrock_port !== null);
  const loader = $derived(d.config.loader.type);

  let support = $state<GeyserSupport | null>(null);
  let failed = $state<string | null>(null);
  let busy = $state(false);
  let port = $state(0);
  $effect(() => {
    port = d.bedrock_port ?? 0;
  });
  $effect(() => {
    const [g, l] = [d.config.game_version, loader];
    support = null;
    failed = null;
    api.host.geyserSupport(g, l).then((s) => (support = s)).catch((e) => (failed = errorText(e)));
  });

  async function set(want: boolean, p?: number) {
    busy = true;
    kickTasks();
    try {
      await api.host.setBedrock(id, want, p);
      toast(!want ? "Bedrock players can't join any more." : p ? `Bedrock players now use port ${p}.` : "Bedrock players can join from the next start.", "success");
    } catch (e) {
      toast(errorText(e), "error", 9000);
    }
    busy = false;
  }
  async function join() {
    try {
      await api.bedrock.join(d.bedrock_port!);
    } catch (e) {
      toast(errorText(e), "error", 9000);
    }
  }
</script>

<section class="card">
  <div class="top">
    <div class="grow">
      <h3>Bedrock players</h3>
      <span class="muted">Friends on phones, consoles and Minecraft for Windows. They don't need Java Edition.</span>
    </div>
    {#if on && phase === "running" && app.bedrock?.some((b) => b.edition === "release")}<button onclick={join}><Icon name="play" size={14} fill /> Join with Bedrock</button>{/if}
    {#if busy}<button disabled><Icon name="spinner" size={15} /> {on ? "Changing…" : "Installing…"}</button>
    {:else if on}<button class="danger-ghost" disabled={!!phase} onclick={() => set(false)}>Turn off</button>
    {:else}<button class="primary" disabled={!!phase || !support?.available} onclick={() => set(true)}>Let Bedrock players join</button>{/if}
  </div>
  {#if phase}<p class="muted small">Stop the server to change this.</p>{/if}

  {#if on}
    {#if support && (support.outdated || !support.available)}
      <p class="hint"><Icon name="alert" size={14} /> Geyser no longer gets updates for Minecraft {d.config.game_version}. Once Bedrock updates, its players won't be able to join.</p>
    {/if}
    <table>
      <thead><tr><th></th><th>Server address</th><th>Port</th></tr></thead>
      <tbody>
        <tr><td>On this computer</td><td><button class="link" onclick={() => copy("localhost")}>localhost</button></td><td>{d.bedrock_port}</td></tr>
        <tr><td>In your home</td><td>{#if d.lan}<button class="link" onclick={() => copy(d.lan!)}>{d.lan}</button>{:else}no network{/if}</td><td>{d.bedrock_port}</td></tr>
        <tr><td>Over the internet</td><td>your public IP address</td><td>{d.bedrock_port}</td></tr>
      </tbody>
    </table>
    <p class="muted">In Bedrock: Play → Servers → Add server. The first time, it may ask whether to trust the server. For friends over the internet, forward port <b>{d.bedrock_port}</b> in your router too, for both <b>TCP and UDP</b>.</p>
    <p class="muted">Their names start with a dot, such as <b>.Steve</b>. Write them that way under Players. Consoles only offer their own list of servers, so most need an extra app to add yours.</p>
    <div class="row">
      <label class="field"><span>Port for Bedrock</span><input type="number" min="1024" max="65535" bind:value={port} disabled={!!phase || busy} /></label>
      {#if port && port !== d.bedrock_port}<button class="primary" disabled={!!phase || busy} onclick={() => set(true, port)}>Save port</button>{/if}
    </div>
  {:else if failed}
    <p class="muted">Couldn't check whether this server can do it: {failed}</p>
  {:else if !support}
    <p class="muted"><Icon name="spinner" size={13} /> Checking whether this server can do it…</p>
  {:else if !support.available}
    <p class="hint"><Icon name="info" size={14} /> {support.reason}</p>
  {:else}
    <p class="muted">Installs the mods Geyser and Floodgate and keeps them up to date.{loader === "vanilla" ? " Your server becomes a Fabric server for this; the world stays, and Java players still join with the normal game." : ""} Bedrock players only get what the normal game has: with mods that every player needs to install, they can't join.</p>
    {#if support.outdated}<p class="hint"><Icon name="alert" size={14} /> Geyser no longer gets updates for Minecraft {d.config.game_version}, so this may stop working when Bedrock updates.</p>{/if}
  {/if}
</section>

<style>
  section { padding: 16px 18px; margin-bottom: 12px; }
  h3 { margin: 0 0 4px; font-size: 14px; }
  p { margin: 10px 0 0; line-height: 1.5; }
  .top { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .grow { flex: 1; min-width: 240px; }
  .small { font-size: 12px; }
  .hint { display: flex; align-items: center; gap: 8px; font-size: 13px; color: #f5c451; }
  table { margin-top: 14px; border-collapse: collapse; font-size: 13px; }
  th { text-align: left; font-weight: 500; color: var(--text-dim); font-size: 12px; }
  th, td { padding: 5px 28px 5px 0; }
  td .link { font-family: var(--mono); font-size: 14px; }
  .row { display: flex; align-items: end; gap: 8px; margin-top: 12px; }
  .field { max-width: 160px; }
</style>
