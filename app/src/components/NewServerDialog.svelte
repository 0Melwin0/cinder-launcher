<script lang="ts">
  import { untrack } from "svelte";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type GeyserSupport, type LoaderKind, type LoaderVersion, type ModSide, type World } from "../lib/api";
  import { app, go, kickTasks, toast } from "../lib/store.svelte";
  import { bytes, loaderName } from "../lib/format";

  let { onclose, instanceId }: { onclose: () => void; instanceId?: string } = $props();

  let mode = $state<"instance" | "scratch">(app.recent.length ? "instance" : "scratch");
  let name = $state("");
  let nameTouched = $state(false);
  let port = $state(25565);
  let memory = $state(4096);
  let memoryTouched = $state(false);
  let system = $state(0);
  let gamemode = $state("survival");
  let difficulty = $state("normal");
  let maxPlayers = $state(10);
  let seed = $state("");
  let whitelist = $state(false);
  let eula = $state(false);
  let bedrock = $state(false);
  /** Empty: the first free one. */
  let bedrockPort = $state<number | null>(null);
  let creating = $state(false);
  const me = $derived(app.accounts.accounts.find((a) => a.id === app.accounts.default_id) ?? null);
  let opMe = $state(true);
  api.host.suggest().then((s) => { port = s.port; system = s.system_memory_mb; }).catch(() => {});

  // ---- from an instance ----
  let source = $state(untrack(() => instanceId ?? app.recent[0]?.id ?? ""));
  const inst = $derived(app.recent.find((i) => i.id === source) ?? null);
  let mods = $state<ModSide[] | null>(null);
  let chosen = $state(new Set<string>());
  let modError = $state<string | null>(null);
  let worlds = $state<World[]>([]);
  let world = $state("");
  let configs = $state(true);
  $effect(() => {
    const id = source;
    mods = null;
    modError = null;
    worlds = [];
    world = "";
    if (!id) return;
    api.host.modSides(id).then((m) => {
      if (id !== source) return;
      mods = m;
      chosen = new Set(m.filter((x) => x.side !== "client").map((x) => x.filename));
    }).catch((e) => id === source && (modError = errorText(e)));
    api.worlds(id).then((w) => id === source && (worlds = w)).catch(() => {});
  });
  const left = $derived((mods ?? []).filter((m) => !chosen.has(m.filename)));
  const groups = $derived([
    { title: "Only for players' own game", note: "Left out: these can stop a server from starting.", items: (mods ?? []).filter((m) => m.side === "client") },
    { title: "Not sure", note: "Nobody says whether these run on servers. If the server won't start, turn these off first.", items: (mods ?? []).filter((m) => m.side === "unknown") },
    { title: "For the server", note: "", items: (mods ?? []).filter((m) => m.side === "server") },
  ]);
  function toggle(f: string) {
    const next = new Set(chosen);
    if (!next.delete(f)) next.add(f);
    chosen = next;
  }

  // ---- from scratch ----
  let versions = $state<string[]>([]);
  let version = $state("");
  let loader = $state<"vanilla" | LoaderKind>("vanilla");
  let builds = $state<LoaderVersion[]>([]);
  let build = $state("");
  let buildState = $state<"" | "loading" | string>("");
  api.listVersions(false).then((v) => {
    versions = v.filter((x) => x.kind === "release").map((x) => x.id);
    if (!version) version = versions[0] ?? "";
  }).catch((e) => toast(errorText(e), "error"));
  $effect(() => {
    const [k, v] = [loader, version];
    builds = [];
    build = "";
    buildState = "";
    if (k === "vanilla" || !v) return;
    buildState = "loading";
    api.loaderVersions(k, v).then((l) => {
      if (k !== loader || v !== version) return;
      builds = l;
      build = (l.find((b) => b.recommended) ?? l[0])?.version ?? "";
      buildState = l.length ? "" : `${loaderName[k]} has no release for Minecraft ${v}.`;
    }).catch((e) => k === loader && v === version && (buildState = errorText(e)));
  });

  const fromInst = $derived(mode === "instance");
  $effect(() => {
    const auto = fromInst ? (inst ? `${inst.name} server` : "") : version ? `${loaderName[loader]} ${version} server` : "";
    if (!nameTouched) name = auto;
  });
  // A starting point; heavy packs need more.
  $effect(() => {
    const n = fromInst ? chosen.size : 0;
    const modded = fromInst ? inst?.loader !== "vanilla" : loader !== "vanilla";
    if (!memoryTouched) memory = n > 80 ? 6144 : modded ? 4096 : 2048;
  });
  // ---- Bedrock players ----
  let geyser = $state<GeyserSupport | null>(null);
  const kind = $derived(fromInst ? inst?.loader : loader);
  const game = $derived(fromInst ? inst?.game_version : version);
  $effect(() => {
    const [g, k] = [game, kind];
    geyser = null;
    if (!g || !k) return;
    api.host.geyserSupport(g, k).then((s) => g === game && k === kind && (geyser = s)).catch(() => {});
  });

  const ready = $derived(!(bedrock && geyser?.available && bedrockPort !== null && (bedrockPort < 1024 || bedrockPort > 65535 || bedrockPort === port)) && !!name.trim() && port >= 1024 && memory >= 512 && (fromInst ? !!inst && !!mods : !!version && (loader === "vanilla" || !!build)));

  async function create() {
    if (!ready) return;
    creating = true;
    try {
      const l = fromInst ? (await api.getInstance(source)).config.loader : loader === "vanilla" ? { type: "vanilla" as const } : { type: loader, version: build };
      const id = await api.host.create({
        name: name.trim(),
        game_version: fromInst ? inst!.game_version : version,
        loader: l as { type: LoaderKind; version: string },
        memory_mb: memory,
        port,
        eula,
        op_me: opMe && !!me,
        properties: { gamemode, difficulty, "max-players": String(maxPlayers), "white-list": String(whitelist), ...(seed.trim() && !(fromInst && world) ? { "level-seed": seed.trim() } : {}) },
        from: fromInst ? { instance_id: source, mods: [...chosen], configs, world: world || null } : null,
      });
      kickTasks();
      if (bedrock && geyser?.available) {
        // The server is there either way; the switch on its page tries again.
        await api.host.setBedrock(id, true, bedrockPort ?? undefined).catch((e) => toast(`Bedrock players can't join yet: ${errorText(e)}`, "error", 9000));
      }
      toast(`Created ${name.trim()}. Downloading the server…`, "success");
      onclose();
      go({ name: "server", id });
    } catch (e) {
      toast(errorText(e), "error", 9000);
    } finally {
      creating = false;
    }
  }
</script>

<Modal title="New server" width={640} {onclose}>
  <div class="form">
    <div class="seg">
      <button class={[{ on: fromInst }]} disabled={!app.recent.length} onclick={() => (mode = "instance")}>From an instance</button>
      <button class={[{ on: !fromInst }]} onclick={() => (mode = "scratch")}>From scratch</button>
    </div>

    {#if fromInst}
      <label class="field">
        <span>Instance</span>
        <select bind:value={source}>
          {#each app.recent as i (i.id)}<option value={i.id}>{i.name} · {i.game_version} {loaderName[i.loader] ?? i.loader}</option>{/each}
        </select>
      </label>
      {#if modError}
        <p class="error">{modError}</p>
      {:else if !mods}
        <p class="muted"><Icon name="spinner" size={14} /> Checking which mods belong on a server…</p>
      {:else if mods.length}
        <details class="mods">
          <summary>Brings <b>{chosen.size}</b> of {mods.length} mods{left.length ? `, leaves out ${left.length}` : ""}. <span class="link">Check the list</span></summary>
          {#each groups.filter((g) => g.items.length) as g}
            <h4>{g.title} <span class="muted">{g.items.length}</span></h4>
            {#if g.note}<p class="muted small">{g.note}</p>{/if}
            {#each g.items as m (m.filename)}
              <label class="mod" title={m.reason}>
                <input type="checkbox" checked={chosen.has(m.filename)} onchange={() => toggle(m.filename)} />
                <span class="mt">{m.title} <span class="muted small">{m.version}</span></span>
                <span class="muted small why">{m.reason}</span>
              </label>
            {/each}
          {/each}
        </details>
        <label class="check"><input type="checkbox" bind:checked={configs} /> Copy the mods' settings too</label>
      {/if}
      <label class="field">
        <span>World</span>
        <select bind:value={world}>
          <option value="">A new world</option>
          {#each worlds.filter((w) => !w.damaged) as w (w.folder)}<option value={w.folder}>Copy of {w.name} ({bytes(w.size)})</option>{/each}
        </select>
      </label>
    {:else}
      <div class="two">
        <label class="field">
          <span>Minecraft version</span>
          <select bind:value={version}>{#each versions as v (v)}<option value={v}>{v}</option>{/each}</select>
        </label>
        {#if loader !== "vanilla"}
          <label class="field">
            <span>{loaderName[loader]} version</span>
            {#if buildState === "loading"}<span class="muted pad"><Icon name="spinner" size={14} /> Finding builds…</span>
            {:else if buildState}<span class="error pad">{buildState}</span>
            {:else}
              <select bind:value={build}>{#each builds as b (b.version)}<option value={b.version}>{b.version}{b.recommended ? " (recommended)" : b.stable ? "" : " (beta)"}</option>{/each}</select>
            {/if}
          </label>
        {/if}
      </div>
      <div class="chips">
        {#each ["vanilla", "fabric", "quilt", "forge", "neoforge"] as const as l}
          <button class={["chip", { active: loader === l }]} onclick={() => (loader = l)}>{loaderName[l]}</button>
        {/each}
      </div>
    {/if}

    <label class="field"><span>Name</span><input bind:value={name} oninput={() => (nameTouched = true)} maxlength="60" /></label>

    <div class="three">
      <label class="field"><span>Game mode</span>
        <select bind:value={gamemode}><option value="survival">Survival</option><option value="creative">Creative</option><option value="adventure">Adventure</option></select>
      </label>
      <label class="field"><span>Difficulty</span>
        <select bind:value={difficulty}><option value="peaceful">Peaceful</option><option value="easy">Easy</option><option value="normal">Normal</option><option value="hard">Hard</option></select>
      </label>
      <label class="field"><span>Max players</span><input type="number" min="1" max="1000" bind:value={maxPlayers} /></label>
      <label class="field"><span>Memory (MB)</span><input type="number" min="512" max="65536" step="512" bind:value={memory} oninput={() => (memoryTouched = true)} /></label>
      <label class="field"><span>Port</span><input type="number" min="1024" max="65535" bind:value={port} /></label>
      {#if !(fromInst && world)}<label class="field"><span>Seed</span><input bind:value={seed} placeholder="Random" /></label>{/if}
    </div>
    {#if system && memory > system * 0.6}
      <p class="warn"><Icon name="alert" size={14} /> This computer has {(system / 1024).toFixed(0)} GB. The server and your own game need room at the same time.</p>
    {/if}

    <label class="check"><input type="checkbox" bind:checked={whitelist} /> Only players I allow can join (whitelist){me ? `. ${me.name} is always on it` : ""}</label>
    {#if me}<label class="check"><input type="checkbox" bind:checked={opMe} /> Make {me.name} an operator (can use commands)</label>{/if}
    {#if geyser}
      <label class={["check", { muted: !geyser.available }]} title={geyser.reason}>
        <input type="checkbox" bind:checked={() => bedrock && geyser!.available, (v) => (bedrock = v)} disabled={!geyser.available} />
        <span>Let Bedrock players join (phones, consoles, Minecraft for Windows){#if !geyser.available}<br /><span class="small">{geyser.reason}</span>{:else if kind === "vanilla"}<br /><span class="muted small">Makes it a Fabric server. Java players still join with the normal game.</span>{/if}</span>
      </label>
      {#if bedrock && geyser.available}
        <label class="field bport"><span>Port for Bedrock players</span><input type="number" min="1024" max="65535" bind:value={bedrockPort} placeholder="Automatic (19132)" /></label>
        {#if bedrockPort === port}<p class="warn"><Icon name="alert" size={14} /> Bedrock players need a different port from Java players.</p>{/if}
      {/if}
    {/if}
    <label class="check eula">
      <input type="checkbox" bind:checked={eula} />
      <span>I accept the <button class="link" onclick={(e) => { e.preventDefault(); api.openUrl("https://aka.ms/MinecraftEULA"); }}>Minecraft EULA</button>. Mojang requires this before a server can start.</span>
    </label>

    <div class="end">
      <button class="ghost" onclick={onclose}>Cancel</button>
      <button class="primary" disabled={!ready || creating} onclick={create}>{#if creating}<Icon name="spinner" size={15} /> Creating…{:else}Create server{/if}</button>
    </div>
  </div>
</Modal>

<style>
  .bport {
    max-width: 220px;
    margin-left: 26px;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 14px;
  }
  p {
    margin: 0;
  }
  .seg {
    display: flex;
    gap: 4px;
    padding: 4px;
    border-radius: var(--radius-sm);
    background: var(--surface-0);
  }
  .seg button {
    flex: 1;
    white-space: nowrap;
    justify-content: center;
    border-color: transparent;
    background: transparent;
    color: var(--text-dim);
  }
  .seg button.on {
    background: var(--surface-3);
    color: var(--text);
  }
  .two {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .three {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 12px;
  }
  .chips {
    display: flex;
    gap: 6px;
    flex-wrap: wrap;
  }
  .pad {
    padding: 8px 0;
    font-size: 13px;
  }
  .mods {
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 10px 12px;
    max-height: 300px;
    overflow-y: auto;
  }
  summary {
    cursor: pointer;
  }
  .link {
    color: var(--accent);
  }
  h4 {
    margin: 14px 0 2px;
    font-size: 13px;
  }
  .small {
    font-size: 12px;
  }
  .mod {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 0;
    cursor: pointer;
  }
  .mt,
  .why {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .mt {
    flex: 1 1 45%;
  }
  .why {
    flex: 1 1 55%;
    text-align: right;
  }
  .warn {
    display: flex;
    gap: 7px;
    align-items: center;
    font-size: 13px;
    color: #f5c451;
  }
  .eula button {
    font-size: inherit;
    vertical-align: baseline;
  }
  .end {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
