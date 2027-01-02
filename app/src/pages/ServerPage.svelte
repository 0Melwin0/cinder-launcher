<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import ContentTab from "../components/ContentTab.svelte";
  import Icon from "../components/Icon.svelte";
  import BedrockFriends from "../components/BedrockFriends.svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import InstanceIcon, { refreshIcons } from "../components/InstanceIcon.svelte";
  import Modal from "../components/Modal.svelte";
  import ServerButton from "../components/ServerButton.svelte";
  import { api, errorText, type Backup, type LogLine, type PlayerAction, type PlayersView, type ServerDetails } from "../lib/api";
  import { app, go, kickTasks, play, toast } from "../lib/store.svelte";
  import { bytes, loaderName } from "../lib/format";

  let { id }: { id: string } = $props();
  type Tab = "console" | "mods" | "players" | "world" | "settings" | "friends";
  const tabs: [Tab, string][] = [["console", "Console"], ["mods", "Mods"], ["players", "Players"], ["world", "World"], ["friends", "Friends"], ["settings", "Settings"]];
  let current = $state<Tab>("console");

  let d = $state<ServerDetails | null>(null);
  let error = $state<string | null>(null);
  const st = $derived(app.serverStates[id]);
  const phase = $derived(st?.phase ?? null);
  const running = $derived(!!phase);

  async function load() {
    try {
      d = await api.host.details(id);
      error = null;
    } catch (e) {
      error = errorText(e);
    }
  }
  $effect(() => {
    void app.instancesVersion;
    void phase; // the server writes its settings and world as it starts
    load();
  });
  /** Do something, say what went wrong. */
  async function run(f: () => Promise<unknown>, ok?: string) {
    try {
      await f();
      if (ok) toast(ok, "success");
      return true;
    } catch (e) {
      toast(errorText(e), "error", 9000);
      return false;
    }
  }

  // ---- console ----
  const MAX_LINES = 5000;
  let logs = $state.raw<LogLine[]>([]);
  let follow = $state(true);
  let box = $state<HTMLDivElement | null>(null);
  let line = $state("");
  let history: string[] = [];
  let at = 0;
  $effect(() => {
    const me = id;
    const stops: (() => void)[] = [];
    let gone = false;
    const keep = (u: () => void) => (gone ? u() : stops.push(u));
    api.gameLog(me).then((l) => (logs = l));
    listen<{ id: string; lines: LogLine[] }>("game-log", (e) => {
      if (e.payload.id === me) logs = logs.concat(e.payload.lines).slice(-MAX_LINES);
    }).then(keep);
    listen<string>("server-log-cleared", (e) => {
      if (e.payload === me) logs = [];
    }).then(keep);
    return () => {
      gone = true;
      stops.forEach((u) => u());
    };
  });
  $effect(() => {
    void logs;
    if (follow && box) queueMicrotask(() => box && (box.scrollTop = box.scrollHeight));
  });
  async function sendLine(e: SubmitEvent) {
    e.preventDefault();
    const l = line.trim();
    if (!l) return;
    if (await run(() => api.host.command(id, l))) {
      if (history.at(-1) !== l) history.push(l);
      at = history.length;
      line = "";
      follow = true;
    }
  }
  function onkeydown(e: KeyboardEvent) {
    if (e.key !== "ArrowUp" && e.key !== "ArrowDown") return;
    e.preventDefault();
    at = Math.max(0, Math.min(history.length, at + (e.key === "ArrowUp" ? -1 : 1)));
    line = history[at] ?? "";
  }

  // ---- join ----
  const client = $derived(d ? (app.recent.find((i) => i.id === d!.client) ?? null) : null);
  const fits = $derived(d ? app.recent.filter((i) => i.game_version === d!.config.game_version && i.loader === d!.config.loader.type) : []);
  let joinOpen = $state(false);
  function join() {
    if (!d) return;
    if (client) play(client, undefined, ["localhost", st?.port ?? d.port]);
    else joinOpen = true;
  }
  async function pickClient(instanceId: string) {
    if (await run(() => api.host.update(id, { client: instanceId }))) {
      await load();
      joinOpen = false;
      join();
    }
  }
  let making = $state(false);
  async function makeClient() {
    making = true;
    if (await run(() => api.host.makeClient(id), "Made an instance to join with.")) {
      await load();
      joinOpen = false;
    }
    making = false;
  }

  // ---- players ----
  let players = $state<PlayersView | null>(null);
  let addName = $state("");
  const loadPlayers = () => api.host.players(id).then((p) => (players = p)).catch((e) => toast(errorText(e), "error"));
  $effect(() => {
    void st?.players;
    void phase;
    if (current === "players") loadPlayers();
  });
  async function act(action: PlayerAction, name: string) {
    if (await run(() => api.host.player(id, action, name))) {
      // A running server rewrites its lists a moment after the command.
      if (running) await new Promise((r) => setTimeout(r, 700));
      await loadPlayers();
    }
  }
  async function add(action: PlayerAction) {
    const n = addName.trim();
    if (!n) return;
    await act(action, n);
    addName = "";
  }
  const has = (l: string[] | undefined, n: string) => !!l?.some((x) => x.toLowerCase() === n.toLowerCase());
  async function setWhitelist(on: boolean) {
    const ok = await run(async () => {
      await api.host.update(id, { properties: { "white-list": String(on) } });
      if (phase === "running") await api.host.command(id, `whitelist ${on ? "on" : "off"}`);
    });
    if (ok) await load();
  }

  // ---- world ----
  let backups = $state<Backup[]>([]);
  let backingUp = $state(false);
  let restoring = $state<Backup | null>(null);
  let newWorldOpen = $state(false);
  let seed = $state("");
  const loadBackups = () => api.host.backups(id).then((b) => (backups = b)).catch((e) => toast(errorText(e), "error"));
  $effect(() => {
    if (current === "world") loadBackups();
  });
  async function backup() {
    backingUp = true;
    await run(() => api.host.backup(id), "World backed up.");
    backingUp = false;
    loadBackups();
  }
  async function restore() {
    const b = restoring;
    restoring = null;
    if (b) await run(() => api.host.restore(id, b.file), "Restored. The world as it was is kept as a backup too.");
    loadBackups();
  }
  async function newWorld() {
    newWorldOpen = false;
    await run(() => api.host.newWorld(id, seed), "The old world is backed up. A new one is made at the next start.");
    seed = "";
    loadBackups();
  }

  // ---- settings ----
  const modes: Record<string, string> = { "0": "survival", "1": "creative", "2": "adventure", "3": "spectator" };
  const levels: Record<string, string> = { "0": "peaceful", "1": "easy", "2": "normal", "3": "hard" };
  const form0 = (d: ServerDetails) => {
    const p = d.properties;
    return {
      name: d.config.name,
      motd: p["motd"] ?? "A Minecraft Server",
      port: d.port,
      bedrock: d.bedrock_port,
      max: Number(p["max-players"] ?? 20),
      gamemode: modes[p["gamemode"]] ?? p["gamemode"] ?? "survival",
      difficulty: levels[p["difficulty"]] ?? p["difficulty"] ?? "easy",
      view: Number(p["view-distance"] ?? 10),
      pvp: p["pvp"] !== "false",
      flight: p["allow-flight"] === "true",
      hardcore: p["hardcore"] === "true",
      blocks: p["enable-command-block"] === "true",
      online: p["online-mode"] !== "false",
      memory: d.config.java.max_memory_mb ?? 4096,
      args: d.config.java.jvm_args.map((a) => (/\s/.test(a) ? `"${a}"` : a)).join(" "),
      java: d.config.java.path ?? "",
    };
  };
  type Form = ReturnType<typeof form0>;
  let form = $state<Form | null>(null);
  let saved = $state("");
  const dirty = $derived(!!form && JSON.stringify(form) !== saved);
  $effect(() => {
    if (!d) return;
    const f = form0(d);
    const text = JSON.stringify(f);
    // Don't throw away what is being typed.
    if (text !== saved && !dirty) {
      form = f;
      saved = text;
    }
  });
  function discard() {
    if (!d) return;
    form = form0(d);
    saved = JSON.stringify(form);
  }
  async function save() {
    if (!form || !d) return;
    const f = $state.snapshot(form);
    const before = form0(d);
    // Only what changed, so other settings stay as the server wrote them.
    const all: [keyof Form, string][] = [["motd", "motd"], ["port", "server-port"], ["max", "max-players"], ["gamemode", "gamemode"], ["difficulty", "difficulty"], ["view", "view-distance"], ["pvp", "pvp"], ["flight", "allow-flight"], ["hardcore", "hardcore"], ["blocks", "enable-command-block"], ["online", "online-mode"]];
    const properties = Object.fromEntries(all.filter(([k]) => f[k] !== before[k]).map(([k, p]) => [p, String(f[k])]));
    const write = async () => {
      await api.host.update(id, { name: f.name, memory_mb: f.memory, jvm_args: f.args, java_path: f.java, properties });
      // After the normal port, which it may not share.
      if (f.bedrock && f.bedrock !== before.bedrock) await api.host.setBedrock(id, true, f.bedrock);
    };
    if (await run(write, running ? "Saved. Restart the server to use the changes." : "Saved.")) {
      saved = JSON.stringify(f);
      await load();
    }
  }
  const clientMemory = $derived(app.settings?.default_max_memory_mb ?? 4096);

  async function setIcon(remove = false) {
    const path = remove ? null : await open({ multiple: false, filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp", "gif"] }] });
    if (!remove && typeof path !== "string") return;
    await run(() => api.host.setIcon(id, path as string | null), running ? "Saved. The game's server list shows it after a restart." : "Saved.");
    refreshIcons();
  }

  let eulaTick = $state(false);
  async function acceptEula() {
    if (await run(() => api.host.acceptEula(id))) await load();
  }
  let deleteOpen = $state(false);
  async function remove() {
    deleteOpen = false;
    if (await run(() => api.host.delete(id), "Server deleted.")) go({ name: "servers" });
  }
  async function copy(text: string) {
    await run(() => navigator.clipboard.writeText(text), `Copied ${text}`);
  }
  const status = { preparing: "Getting its files", starting: "Starting", running: "Online", stopping: "Saving and stopping" };
</script>

<div class="page">
  <button class="ghost back" onclick={() => go({ name: "servers" })}><Icon name="back" size={16} /> Servers</button>
  {#if error}
    <p class="error">{error}</p>
  {:else if d}
    <header class="head">
      <InstanceIcon {id} name={d.config.name} icon={d.config.icon ?? null} size={72} />
      <div class="title">
        <h1>{d.config.name}</h1>
        <div class="muted">Minecraft {d.config.game_version} · {loaderName[d.config.loader.type]}{"version" in d.config.loader ? ` ${d.config.loader.version}` : ""}</div>
        <div class={["state", phase]}><i></i>{phase ? status[phase] : "Offline"}{phase === "running" ? ` · ${st.players.length} playing` : ""} · port {st?.port ?? d.port}</div>
      </div>
      <div class="actions">
        <button class="ghost" onclick={() => run(() => api.host.open(id))} aria-label="Open folder" title="Open folder"><Icon name="folder" size={17} /></button>
        {#if phase === "running"}<button class="primary" onclick={join}><Icon name="play" size={15} fill /> Join</button>{/if}
        {#if phase === "stopping" || phase === "starting"}<button class="danger" onclick={() => run(() => api.host.kill(id))} title="Ends the server without saving">Force stop</button>{/if}
        {#if d.eula || running}<ServerButton {id} />{/if}
      </div>
    </header>

    {#if !d.eula}
      <div class="card eula">
        <label class="check"><input type="checkbox" bind:checked={eulaTick} /><span>I accept the <button class="link" onclick={(e) => { e.preventDefault(); api.openUrl("https://aka.ms/MinecraftEULA"); }}>Minecraft EULA</button>. Mojang requires this before a server can start.</span></label>
        <button class="primary" disabled={!eulaTick} onclick={acceptEula}>Continue</button>
      </div>
    {/if}
    {#if st?.error && !phase}
      <div class="banner error"><Icon name="alert" size={16} /> <span>{st.error}</span></div>
    {/if}

    <div class="tabs">
      {#each tabs as [t, label]}<button class={[{ active: current === t }]} onclick={() => (current = t)}>{label}</button>{/each}
    </div>

    {#if current === "console"}
      <div class="log" bind:this={box} onscroll={() => box && (follow = box.scrollHeight - box.scrollTop - box.clientHeight < 40)}>
        {#each logs as l, n (n)}<div class="line {l.level}">{l.text}</div>{:else}<div class="muted">Start the server to see its console here.</div>{/each}
      </div>
      <form class="cmd" onsubmit={sendLine}>
        <span class="muted">&gt;</span>
        <input bind:value={line} {onkeydown} disabled={phase !== "running" && phase !== "starting"} placeholder={running ? "Type a command, such as time set day" : "The server isn't running"} spellcheck="false" autocomplete="off" />
        <button disabled={!line.trim() || (phase !== "running" && phase !== "starting")}>Send</button>
      </form>
    {:else if current === "mods"}
      {#if running}<p class="hint"><Icon name="alert" size={14} /> Changes to mods count from the next start. Players need the same mods, apart from client-only ones.</p>{/if}
      <ContentTab {id} name={d.config.name} vanilla={d.config.loader.type === "vanilla"} server />
    {:else if current === "players"}
      <section class="card">
        <h3>Playing now</h3>
        {#each players?.online ?? [] as n (n)}
          <div class="player"><b>{n}</b><span class="grow"></span>
            {#if !has(players?.ops, n)}<button class="sm" onclick={() => act("op", n)}>Make operator</button>{/if}
            <button class="sm" onclick={() => act("kick", n)}>Kick</button>
            <button class="sm danger-ghost" onclick={() => act("ban", n)}>Ban</button>
          </div>
        {:else}<p class="muted">Nobody is playing.</p>{/each}
      </section>
      <section class="card">
        <h3>Add a player</h3>
        <div class="row">
          <input class="grow" bind:value={addName} placeholder={d.bedrock_port ? "Minecraft name, or .name for Bedrock" : "Minecraft name"} maxlength="17" spellcheck="false" />
          <button disabled={!addName.trim() || phase === "starting"} onclick={() => add("allow")}>Whitelist</button>
          <button disabled={!addName.trim() || phase === "starting"} onclick={() => add("op")}>Operator</button>
          <button class="danger-ghost" disabled={!addName.trim() || phase === "starting"} onclick={() => add("ban")}>Ban</button>
        </div>
        <label class="check"><input type="checkbox" checked={d.properties["white-list"] === "true"} onchange={(e) => setWhitelist(e.currentTarget.checked)} /> Only whitelisted players can join</label>
      </section>
      <div class="lists">
        {@render list("Whitelist", players?.whitelist, "disallow")}
        {@render list("Operators", players?.ops, "deop")}
        {@render list("Banned", players?.banned, "pardon")}
      </div>
    {:else if current === "world"}
      <section class="card">
        <div class="row">
          <div class="grow">
            <h3>{d.world_folder}</h3>
            <span class="muted">{d.world ? `${bytes(d.world.size)}${d.world.version ? ` · ${d.world.version}` : ""}` : "Made when the server first starts."}</span>
          </div>
          <button disabled={!d.world || backingUp || phase === "starting" || phase === "stopping"} onclick={backup}>{#if backingUp}<Icon name="spinner" size={15} />{:else}<Icon name="archive" size={15} />{/if} Back up</button>
          <button disabled={!d.world} onclick={() => run(() => api.host.open(id, "world"))}><Icon name="folder" size={15} /> Open folder</button>
          <button disabled={!d.world || running} onclick={() => (newWorldOpen = true)}><Icon name="globe" size={15} /> New world…</button>
        </div>
      </section>
      <section class="card">
        <h3>Backups</h3>
        {#each backups as b (b.file)}
          <div class="player">
            <b>{new Date(b.created * 1000).toLocaleString()}</b> <span class="muted small grow">{bytes(b.size)}</span>
            <button class="sm" disabled={running} onclick={() => (restoring = b)}>Restore</button>
            <button class="ghost icon" aria-label="Delete backup" onclick={async () => { await run(() => api.host.deleteBackup(id, b.file)); loadBackups(); }}><Icon name="trash" size={14} /></button>
          </div>
        {:else}<p class="muted">No backups yet.</p>{/each}
        {#if running}<p class="muted small">Stop the server to restore a backup or start a new world.</p>{/if}
      </section>
    {:else if current === "friends"}
      <section class="card">
        <h3>On this computer</h3>
        {@render address(`localhost:${d.port}`)}
        <h3>In your home</h3>
        {#if d.lan}{@render address(`${d.lan}:${d.port}`)}<p class="muted">For anyone on the same Wi-Fi or network. If Windows asks whether Java may use the network, allow it, or they can't connect.</p>
        {:else}<p class="muted">This computer isn't on a network right now.</p>{/if}
        <h3>Over the internet</h3>
        <p class="muted">Your router blocks visitors until you open the port to them:</p>
        <ol>
          <li>Open your router's settings page and find “Port forwarding”.</li>
          <li>Forward TCP port <b>{d.port}</b> to <b>{d.lan ?? "this computer's address"}</b>, port <b>{d.port}</b>.</li>
          <li>Give friends your public IP address (search the web for “what is my IP”), followed by <b>:{d.port}</b>.</li>
        </ol>
        <p class="muted">Anyone with that address can find the server and learn roughly where you live, so share it only with people you trust, and turn on the whitelist under Players. Some internet providers don't allow this at all.</p>
      </section>
      <BedrockFriends {id} {d} {copy} />
    {:else if form}
      <section class="card form">
        <h3>Server</h3>
        <div class="row icon">
          <InstanceIcon {id} name={d.config.name} icon={d.config.icon ?? null} size={48} />
          <button onclick={() => setIcon()}>Choose picture…</button>
          {#if d.config.icon}<button class="ghost" onclick={() => setIcon(true)}>Remove</button>{/if}
          <span class="muted small">Players see this picture in their server list.</span>
        </div>
        <div class="grid">
          <label class="field"><span>Name</span><input bind:value={form.name} maxlength="60" /></label>
          <label class="field"><span>Message in the server list</span><input bind:value={form.motd} /></label>
          <label class="field"><span>Port</span><input type="number" min="1024" max="65535" bind:value={form.port} /></label>
          {#if d.bedrock_port}<label class="field" title={running ? "Stop the server to change this" : undefined}><span>Port for Bedrock players{running ? " (stop the server to change)" : ""}</span><input type="number" min="1024" max="65535" bind:value={form.bedrock} disabled={running} /></label>{/if}
          <label class="field"><span>Max players</span><input type="number" min="1" max="1000" bind:value={form.max} /></label>
          <label class="field"><span>Game mode for new players</span><select bind:value={form.gamemode}>{#each Object.values(modes) as m}<option value={m}>{m[0].toUpperCase() + m.slice(1)}</option>{/each}</select></label>
          <label class="field"><span>Difficulty</span><select bind:value={form.difficulty}>{#each Object.values(levels) as m}<option value={m}>{m[0].toUpperCase() + m.slice(1)}</option>{/each}</select></label>
          <label class="field"><span>View distance (chunks)</span><input type="number" min="2" max="32" bind:value={form.view} /></label>
        </div>
        <div class="checks">
          <label class="check"><input type="checkbox" bind:checked={form.pvp} /> Players can fight each other</label>
          <label class="check"><input type="checkbox" bind:checked={form.hardcore} /> Hardcore</label>
          <label class="check"><input type="checkbox" bind:checked={form.blocks} /> Command blocks</label>
          <label class="check"><input type="checkbox" bind:checked={form.flight} /> Don't kick players for flying (for mods with jetpacks)</label>
          <label class="check"><input type="checkbox" bind:checked={form.online} /> Check that players own Minecraft</label>
        </div>
        {#if !form.online}<p class="hint"><Icon name="alert" size={14} /> Without this check anyone can join under any name, including an operator's.</p>{/if}
      </section>
      <section class="card form">
        <h3>Memory and Java</h3>
        <div class="grid">
          <label class="field"><span>Memory (MB)</span><input type="number" min="512" max="65536" step="512" bind:value={form.memory} /></label>
          <label class="field"><span>Java (empty = automatic)</span><input bind:value={form.java} spellcheck="false" /></label>
          <label class="field wide"><span>Extra Java arguments</span><input bind:value={form.args} spellcheck="false" /></label>
        </div>
        {#if d.system_memory_mb && form.memory + clientMemory > d.system_memory_mb * 0.8}
          <p class="hint"><Icon name="alert" size={14} /> The server ({(form.memory / 1024).toFixed(1)} GB) and your game ({(clientMemory / 1024).toFixed(1)} GB) together need most of this computer's {(d.system_memory_mb / 1024).toFixed(0)} GB. Playing here while it runs may stutter.</p>
        {/if}
      </section>
      <section class="card form">
        <h3>More</h3>
        <div class="row">
          <button onclick={() => run(() => api.host.open(id, "properties"))}><Icon name="folder" size={15} /> Open server.properties</button>
          <button disabled={running} onclick={() => { kickTasks(); run(() => api.host.repair(id), "Server files checked."); }}><Icon name="wrench" size={15} /> Repair files</button>
          <button class="danger-ghost" disabled={running} onclick={() => (deleteOpen = true)}><Icon name="trash" size={15} /> Delete server</button>
        </div>
      </section>
      <div class={["save-bar", { show: dirty }]}>
        <span>Unsaved changes</span>
        <button class="ghost" onclick={discard}>Discard</button>
        <button class="primary" onclick={save} disabled={!form.name.trim() || !form.memory || !form.port || (!!d.bedrock_port && !form.bedrock)}>Save</button>
      </div>
    {/if}
  {/if}
</div>

{#snippet list(title: string, names: string[] | undefined, undo: PlayerAction)}
  <section class="card">
    <h3>{title}</h3>
    {#each names ?? [] as n (n)}<div class="player"><span class="grow">{n}</span><button class="ghost icon" aria-label={`Remove ${n}`} onclick={() => act(undo, n)}><Icon name="trash" size={14} /></button></div>
    {:else}<p class="muted">Nobody.</p>{/each}
  </section>
{/snippet}
{#snippet address(a: string)}
  <div class="addr"><code>{a}</code><button class="sm" onclick={() => copy(a)}><Icon name="copy" size={13} /> Copy</button></div>
{/snippet}

{#if joinOpen && d}
  <Modal title="Join with which instance?" width={480} onclose={() => (joinOpen = false)}>
    <p class="muted">You need the same Minecraft version, loader and mods as the server.</p>
    <div class="picks">
      {#each fits as i (i.id)}<button onclick={() => pickClient(i.id)}><InstanceIcon id={i.id} name={i.name} icon={i.icon} size={28} /> {i.name} <span class="muted small">{i.mod_count} mods</span></button>{/each}
    </div>
    <button class="primary" disabled={making} onclick={makeClient}><Icon name={making ? "spinner" : "plus"} size={15} /> Make one with the server's mods</button>
  </Modal>
{/if}
{#if restoring}
  <Modal title="Restore this backup?" width={440} onclose={() => (restoring = null)}>
    <p>The world goes back to {new Date(restoring.created * 1000).toLocaleString()}. How it is now is backed up first.</p>
    <div class="end"><button class="ghost" onclick={() => (restoring = null)}>Cancel</button><button class="primary" onclick={restore}>Restore</button></div>
  </Modal>
{/if}
{#if newWorldOpen}
  <Modal title="Start a new world?" width={440} onclose={() => (newWorldOpen = false)}>
    <p>The current world is backed up, then removed. The server makes a new one when it next starts.</p>
    <label class="field"><span>Seed</span><input bind:value={seed} placeholder="Random" /></label>
    <div class="end"><button class="ghost" onclick={() => (newWorldOpen = false)}>Cancel</button><button class="primary" onclick={newWorld}>Back up and start new</button></div>
  </Modal>
{/if}
{#if deleteOpen && d}
  <Modal title="Delete server?" width={440} onclose={() => (deleteOpen = false)}>
    <p>“{d.config.name}” will be permanently deleted, with its world, world backups, mods and settings. This can't be undone.</p>
    <div class="end"><button class="ghost" onclick={() => (deleteOpen = false)}>Cancel</button><button class="danger" onclick={remove}>Delete permanently</button></div>
  </Modal>
{/if}

<style>
  .back { margin-bottom: 12px; }
  .head { display: flex; align-items: center; gap: 20px; }
  .title { flex: 1; min-width: 0; }
  h1 { margin: 0 0 4px; font-size: 26px; }
  h3 { margin: 0 0 6px; font-size: 14px; }
  .actions, .row { display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }
  .row.icon { margin: 4px 0 14px; }
  .grow { flex: 1; min-width: 0; }
  .small { font-size: 12px; }
  .state { display: flex; align-items: center; gap: 7px; font-size: 13px; margin-top: 6px; }
  .state i { width: 8px; height: 8px; border-radius: 50%; background: var(--text-dim); }
  .state.preparing i, .state.starting i, .state.stopping i { background: #f5a524; }
  .state.running i { background: #34c77b; }
  .eula { margin-top: 16px; display: flex; align-items: center; justify-content: space-between; gap: 16px; padding: 14px 16px; }
  .eula .link { font-size: inherit; vertical-align: baseline; }
  .banner { margin-top: 16px; display: flex; align-items: center; gap: 8px; padding: 10px 14px; border-radius: var(--radius-sm); background: rgba(239, 68, 68, 0.1); border: 1px solid rgba(239, 68, 68, 0.35); font-size: 13px; white-space: pre-wrap; }
  .tabs { display: flex; gap: 4px; margin: 22px 0 16px; border-bottom: 1px solid var(--border); }
  .tabs button { border: 0; background: transparent; color: var(--text-dim); padding: 10px 14px; border-radius: 0; border-bottom: 2px solid transparent; margin-bottom: -1px; }
  .tabs button.active { color: var(--text); border-bottom-color: var(--accent); }
  .log { height: calc(100vh - 340px); min-height: 220px; overflow: auto; background: #0a0c10; color: #d5dae2; border: 1px solid var(--border); border-radius: var(--radius) var(--radius) 0 0; padding: 10px 12px; font-family: var(--mono); font-size: 12px; line-height: 1.55; }
  .line { white-space: pre-wrap; word-break: break-word; }
  .line.warn { color: #f5c451; }
  .line.error { color: #ff7b72; }
  .line.debug { color: #7d8590; }
  .cmd { display: flex; align-items: center; gap: 8px; padding: 6px 6px 6px 12px; background: #0a0c10; border: 1px solid var(--border); border-top: 0; border-radius: 0 0 var(--radius) var(--radius); font-family: var(--mono); }
  .cmd input { flex: 1; border: 0; background: transparent; color: #d5dae2; font-family: inherit; font-size: 13px; box-shadow: none; outline: none; }
  section.card { padding: 16px 18px; margin-bottom: 12px; }
  .card p { margin: 6px 0; line-height: 1.5; }
  .player { display: flex; align-items: center; gap: 8px; padding: 6px 0; }
  .check { margin-top: 10px; }
  .eula .check { margin: 0; }
  .lists { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 12px; }
  .hint { display: flex; align-items: center; gap: 8px; font-size: 13px; color: #f5c451; margin: 0 0 12px; }
  .form .hint { margin: 12px 0 0; }
  .grid { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; }
  .wide { grid-column: 1 / -1; }
  .checks { display: grid; gap: 2px; margin-top: 6px; }
  .addr { display: flex; align-items: center; gap: 10px; margin: 0 0 14px; }
  .addr code { font-family: var(--mono); font-size: 15px; user-select: text; }
  ol { margin: 6px 0; padding-left: 20px; line-height: 1.7; }
  .picks { display: flex; flex-direction: column; gap: 6px; margin: 12px 0; }
  .picks button { justify-content: flex-start; }
  .end { display: flex; justify-content: flex-end; gap: 8px; margin-top: 16px; }
  .save-bar { position: fixed; left: 50%; bottom: 20px; transform: translate(-50%, 120px); display: flex; align-items: center; gap: 10px; padding: 10px 12px 10px 18px; background: var(--surface-2); border: 1px solid var(--border-strong); border-radius: var(--radius); box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5); transition: transform 0.2s cubic-bezier(0.2, 0.9, 0.3, 1.1); z-index: 20; }
  .save-bar.show { transform: translate(-50%, 0); }
</style>
