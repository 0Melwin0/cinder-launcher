<script lang="ts">
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type Server, type ServerStatus } from "../lib/api";
  import { toast } from "../lib/store.svelte";

  let { id, running }: { id: string; running: boolean } = $props();

  let servers = $state<Server[] | null>(null);
  let error = $state<string | null>(null);
  let status = $state<Record<string, ServerStatus | string | "…">>({});
  let edit = $state<{ index: number | null; name: string; ip: string; textures: "ask" | "yes" | "no" } | null>(null);

  async function load() {
    try {
      servers = await api.servers(id);
      error = null;
      pingAll();
    } catch (e) {
      error = errorText(e);
    }
  }
  $effect(() => {
    void id;
    load();
  });

  function pingAll() {
    for (const s of servers ?? []) ping(s.ip);
  }
  async function ping(ip: string) {
    status[ip] = "…";
    try {
      status[ip] = await api.pingServer(ip);
    } catch (e) {
      status[ip] = errorText(e);
    }
  }

  async function save(list: Server[]) {
    try {
      await api.saveServers(id, list);
      await load();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  function openEdit(i: number | null) {
    const s = i === null ? null : servers![i];
    edit = {
      index: i,
      name: s?.name ?? "Minecraft Server",
      ip: s?.ip ?? "",
      textures: s?.accept_textures == null ? "ask" : s.accept_textures ? "yes" : "no",
    };
  }
  async function saveEdit() {
    if (!edit || !servers) return;
    const s: Server = {
      name: edit.name.trim() || "Minecraft Server",
      ip: edit.ip.trim(),
      icon: edit.index === null ? null : servers[edit.index].icon,
      accept_textures: edit.textures === "ask" ? null : edit.textures === "yes",
    };
    const list = [...servers];
    if (edit.index === null) list.push(s);
    else list[edit.index] = s;
    edit = null;
    await save(list);
  }
  function move(i: number, d: number) {
    if (!servers) return;
    const list = [...servers];
    [list[i], list[i + d]] = [list[i + d], list[i]];
    save(list);
  }
  function remove(i: number) {
    if (!servers) return;
    save(servers.filter((_, j) => j !== i));
  }
  const iconSrc = (s: Server) => {
    const st = status[s.ip];
    const b64 = typeof st === "object" && st.icon ? st.icon : s.icon;
    return b64 ? `data:image/png;base64,${b64}` : null;
  };
</script>

{#snippet statusLine(st: ServerStatus | string | undefined)}
          {#if st === "…"}
            <span class="muted small"><Icon name="spinner" size={12} /> Pinging…</span>
          {:else if typeof st === "string"}
            <span class="small off">Offline · {st}</span>
          {:else if st}
            <span class="small"><span class="on">●</span> {st.online}/{st.max} online · {st.version} · {st.latency_ms} ms</span>
            {#if st.motd}<span class="muted small motd">{st.motd}</span>{/if}
          {/if}
{/snippet}

<div class="bar">
  <span class="muted small">The game's multiplayer list.{running ? " Close the game to change it." : ""}</span>
  <div class="row">
    <button onclick={pingAll}><Icon name="refresh" size={15} /> Refresh</button>
    <button class="primary" disabled={running} onclick={() => openEdit(null)}><Icon name="plus" size={15} /> Add server</button>
  </div>
</div>

{#if error}
  <p class="error">{error}</p>
{:else if !servers}
  <p class="muted"><Icon name="spinner" size={16} /> Loading…</p>
{:else if !servers.length}
  <div class="card empty"><Icon name="server" size={30} /><p class="muted">No servers yet.</p></div>
{:else}
  <div class="list">
    {#each servers as s, i (i + s.ip)}
      <div class="card server">
        {#if iconSrc(s)}<img src={iconSrc(s)} alt="" />{:else}<div class="noicon"><Icon name="server" size={22} /></div>{/if}
        <div class="info">
          <b>{s.name}</b>
          <span class="muted small mono">{s.ip}</span>
          {@render statusLine(status[s.ip])}
        </div>
        <div class="row">
          <button class="ghost icon" disabled={running || i === 0} onclick={() => move(i, -1)} aria-label="Move up"><Icon name="back" size={14} /></button>
          <button class="ghost icon down" disabled={running || i === servers.length - 1} onclick={() => move(i, 1)} aria-label="Move down"><Icon name="back" size={14} /></button>
          <button class="ghost" disabled={running} onclick={() => openEdit(i)}>Edit</button>
          <button class="ghost icon" disabled={running} onclick={() => remove(i)} aria-label="Remove"><Icon name="trash" size={14} /></button>
        </div>
      </div>
    {/each}
  </div>
  <p class="muted small">Servers that only work through a DNS SRV record show as offline here but still work in the game.</p>
{/if}

{#if edit}
  <Modal title={edit.index === null ? "Add server" : "Edit server"} width={440} onclose={() => (edit = null)}>
    <div class="form">
      <label class="field"><span>Name</span><input bind:value={edit.name} /></label>
      <label class="field"><span>Address</span><input bind:value={edit.ip} placeholder="play.example.net or 1.2.3.4:25565" spellcheck="false" /></label>
      <label class="field"><span>Server resource packs</span>
        <select bind:value={edit.textures}>
          <option value="ask">Ask</option>
          <option value="yes">Accept</option>
          <option value="no">Refuse</option>
        </select>
      </label>
      <div class="row end">
        <button onclick={() => (edit = null)}>Cancel</button>
        <button class="primary" disabled={!edit.ip.trim()} onclick={saveEdit}>Save</button>
      </div>
    </div>
  </Modal>
{/if}

<style>
  .bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 12px;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .server {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 10px 12px;
  }
  .server img,
  .noicon {
    width: 48px;
    height: 48px;
    border-radius: var(--radius-sm);
    image-rendering: pixelated;
    flex: none;
  }
  .noicon {
    display: grid;
    place-items: center;
    background: var(--surface-2);
  }
  .info {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
    min-width: 0;
  }
  .motd {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .on {
    color: #4ade80;
  }
  .off {
    color: var(--danger);
  }
  .down :global(svg),
  .row button[aria-label="Move up"] :global(svg) {
    transform: rotate(90deg);
  }
  .down :global(svg) {
    transform: rotate(-90deg);
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .field {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .end {
    justify-content: flex-end;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 30px;
  }
</style>
