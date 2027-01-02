<script lang="ts">
  import { untrack } from "svelte";
  import { listen } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import InstanceIcon, { glyphs, palettes, parseIcon, refreshIcons } from "../components/InstanceIcon.svelte";
  import PlayButton from "../components/PlayButton.svelte";
  import Icon from "../components/Icon.svelte";
  import Modal from "../components/Modal.svelte";
  import NewServerDialog from "../components/NewServerDialog.svelte";
  import ContentTab from "../components/ContentTab.svelte";
  import WorldsTab from "../components/WorldsTab.svelte";
  import ScreenshotsTab from "../components/ScreenshotsTab.svelte";
  import ServersTab from "../components/ServersTab.svelte";
  import PackPanel from "../components/PackPanel.svelte";
  import ExportDialog from "../components/ExportDialog.svelte";
  import { api, errorText, type InstanceDetails, type JavaView, type LogLine } from "../lib/api";
  import { app, go, toast, kickTasks } from "../lib/store.svelte";
  import { duration, loaderName, relativeTime } from "../lib/format";

  type Tab = "overview" | "content" | "worlds" | "screenshots" | "servers" | "settings" | "logs";
  let { id, tab = "overview" }: { id: string; tab?: Tab } = $props();
  let exportOpen = $state(false);
  const tabs: [Tab, string][] = [
    ["overview", "Overview"],
    ["content", "Content"],
    ["worlds", "Worlds"],
    ["screenshots", "Screenshots"],
    ["servers", "Servers"],
    ["settings", "Settings"],
    ["logs", "Logs"],
  ];

  let inst = $state<InstanceDetails | null>(null);
  let javas = $state<JavaView[]>([]);
  let error = $state<string | null>(null);
  let current = $state(untrack(() => tab));
  // A new route to this same page (e.g. "open logs on launch") switches the tab.
  $effect(() => {
    void app.route;
    const t = tab;
    untrack(() => (current = t));
  });
  $effect(() => {
    if (current === "settings") api.javaList().then((l) => (javas = l)).catch(() => {});
  });
  async function browseJava() {
    const path = await open({ multiple: false, filters: [{ name: "Java", extensions: navigator.userAgent.includes("Windows") ? ["exe"] : ["*"] }] });
    if (typeof path === "string") {
      form.javaPath = path;
      dirty = true;
    }
  }

  // Settings form (strings so empty = default).
  // Launch overrides: `use` = follow the global setting.
  type Hook = { use: boolean; value: string };
  const hook = (v: string | null): Hook => ({ use: v === null, value: v ?? "" });
  const hooks = [
    { key: "pre", label: "Pre-launch command", global: "pre_launch" },
    { key: "wrapper", label: "Wrapper command", global: "wrapper" },
    { key: "post", label: "Post-exit command", global: "post_exit" },
  ] as const;
  let form = $state({
    name: "", category: "", maxMem: "", minMem: "", javaPath: "", jvmArgs: "", width: "", height: "", notes: "",
    pre: hook(null), post: hook(null), wrapper: hook(null), env: "", fullscreen: "default" as "default" | "on" | "off",
  });
  let dirty = $state(false);
  // What the instance's modpack recommends, if it came from one that does.
  let packMemory = $state<number | null>(null);
  $effect(() => {
    const mine = id;
    packMemory = null;
    const read = () => api.packStatus(mine).then((p) => mine === id && (packMemory = p?.memory_mb ?? null)).catch(() => {});
    read();
    // Known only once an import is done.
    const un = listen<string>("content-changed", (e) => {
      if (e.payload === mine) read();
    });
    return () => {
      un.then((f) => f());
    };
  });

  async function load() {
    try {
      inst = await api.getInstance(id);
      error = null;
      if (!dirty) resetForm();
    } catch (e) {
      error = errorText(e);
    }
  }
  function resetForm() {
    if (!inst) return;
    const c = inst.config;
    form = {
      name: c.name,
      category: c.category ?? "",
      maxMem: c.java.max_memory_mb?.toString() ?? "",
      minMem: c.java.min_memory_mb?.toString() ?? "",
      javaPath: c.java.path ?? "",
      jvmArgs: c.java.jvm_args.join(" "),
      width: c.resolution?.[0]?.toString() ?? "",
      height: c.resolution?.[1]?.toString() ?? "",
      notes: c.notes,
      pre: hook(c.launch?.pre_launch ?? null),
      post: hook(c.launch?.post_exit ?? null),
      wrapper: hook(c.launch?.wrapper ?? null),
      env: c.launch?.env ?? "",
      fullscreen: c.launch?.fullscreen == null ? "default" : c.launch.fullscreen ? "on" : "off",
    };
    dirty = false;
  }
  $effect(() => {
    void id;
    void app.instancesVersion;
    load();
  });
  $effect(() => {
    // Refresh "busy" when downloads change.
    void app.tasks.length;
    if (inst) api.getInstance(id).then((r) => inst && (inst.busy = r.busy));
  });

  async function save() {
    if (!inst) return;
    const num = (s: string) => (s.trim() ? Math.max(0, Math.floor(Number(s))) || 0 : 0);
    try {
      await api.updateInstance(id, {
        name: form.name,
        category: form.category,
        max_memory_mb: num(form.maxMem),
        min_memory_mb: num(form.minMem),
        java_path: form.javaPath,
        jvm_args: form.jvmArgs,
        resolution: [num(form.width), num(form.height)],
        notes: form.notes,
        launch: {
          pre_launch: form.pre.use ? null : form.pre.value,
          post_exit: form.post.use ? null : form.post.value,
          wrapper: form.wrapper.use ? null : form.wrapper.value,
          env: form.env.trim() ? form.env : null,
          fullscreen: form.fullscreen === "default" ? null : form.fullscreen === "on",
        },
      });
      dirty = false;
      toast("Settings saved", "success", 2500);
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  const iconParts = $derived(parseIcon(inst?.config.icon));
  async function setIcon(icon: string) {
    try {
      await api.updateInstance(id, { icon });
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  function pickPalette(p: string) {
    setIcon(iconParts.glyph ? `glyph:${iconParts.glyph}:${p}` : `color:${p}`);
  }
  function pickGlyph(g: string | null) {
    const p = iconParts.palette ?? Object.keys(palettes)[0];
    setIcon(g ? `glyph:${g}:${p}` : `color:${p}`);
  }
  async function chooseImage() {
    const path = await open({ multiple: false, filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp", "gif"] }] });
    if (typeof path === "string") {
      try {
        await api.setInstanceIcon(id, path);
        refreshIcons();
      } catch (e) {
        toast(errorText(e), "error");
      }
    }
  }

  // ---- logs ----
  let logs = $state<LogLine[]>([]);
  let logFilter = $state("");
  let follow = $state(true);
  let logBox = $state<HTMLDivElement | null>(null);
  const MAX_LINES = 5000;
  $effect(() => {
    const myId = id;
    let unlisten: (() => void) | undefined;
    api.gameLog(myId).then((l) => (logs = l));
    listen<{ id: string; lines: LogLine[] }>("game-log", (e) => {
      if (e.payload.id !== myId) return;
      const next = logs.concat(e.payload.lines);
      logs = next.length > MAX_LINES ? next.slice(next.length - MAX_LINES) : next;
    }).then((u) => (unlisten = u));
    return () => unlisten?.();
  });
  const shownLogs = $derived(logFilter ? logs.filter((l) => l.text.toLowerCase().includes(logFilter.toLowerCase())) : logs);
  $effect(() => {
    void shownLogs.length;
    if (follow && logBox && current === "logs") queueMicrotask(() => logBox && (logBox.scrollTop = logBox.scrollHeight));
  });

  // ---- actions ----
  let cloneOpen = $state(false);
  let serverOpen = $state(false);
  let cloneName = $state("");
  let deleteOpen = $state(false);

  async function doClone() {
    try {
      const newId = await api.cloneInstance(id, cloneName);
      cloneOpen = false;
      toast(`Copied to ${cloneName}`, "success");
      go({ name: "instance", id: newId });
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  async function doDelete() {
    try {
      const name = inst?.config.name ?? "Instance";
      await api.deleteInstance(id);
      deleteOpen = false;
      toast(`${name} was deleted`);
      go({ name: "library" });
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  async function repair() {
    try {
      const p = api.repair(id);
      kickTasks();
      await p;
      toast("All game files verified", "success");
    } catch (e) {
      toast(errorText(e), "error");
    }
  }
  const gs = $derived(app.games[id]);
</script>

<div class="page">
  <button class="ghost back" onclick={() => go({ name: "library" })}><Icon name="back" size={16} /> Library</button>

  {#if error}
    <div class="card pad error">{error}</div>
  {:else if inst}
    <header class="head">
      <InstanceIcon id={inst.config.id} name={inst.config.name} icon={inst.config.icon} size={84} />
      <div class="title">
        <h1>
          {inst.config.name}
          <button class={["star", { on: inst.config.favorite }]} onclick={() => api.updateInstance(id, { favorite: !inst!.config.favorite })} aria-label="Favorite">
            <Icon name="star" size={18} fill={inst.config.favorite} />
          </button>
        </h1>
        <div class="muted">
          Minecraft {inst.config.game_version}{inst.config.loader.type !== "vanilla" ? ` · ${loaderName[inst.config.loader.type]} ${inst.config.loader.version ?? ""}` : ""}{inst.config.category ? ` · ${inst.config.category}` : ""}
          {#if inst.busy}<span class="busy"><Icon name="spinner" size={13} /> Downloading</span>{/if}
        </div>
      </div>
      <PlayButton {id} name={inst.config.name} />
    </header>

    {#if gs?.state === "failed"}
      <div class="banner error"><Icon name="alert" size={16} /> {gs.error}</div>
    {:else if gs?.state === "exited" && gs.crashed}
      <div class="banner error"><Icon name="alert" size={16} /> The game crashed (exit code {gs.code}). <button class="link" onclick={() => (current = "logs")}>Open logs</button></div>
    {/if}

    <nav class="tabs">
      {#each tabs as [k, label]}
        <button class={[{ active: current === k }]} onclick={() => (current = k)}>{label}</button>
      {/each}
    </nav>

    {#if current === "overview"}
      <div class="stats">
        <div class="stat card"><span class="muted">Time played</span><b>{duration(inst.config.play_time_secs)}</b></div>
        <div class="stat card"><span class="muted">Last played</span><b>{relativeTime(inst.config.last_played)}</b></div>
        <button class="stat card statlink" onclick={() => (current = "content")}><span class="muted">Mods</span><b>{inst.mod_count}</b></button>
        <div class="stat card"><span class="muted">Created</span><b>{new Date(inst.config.created_at * 1000).toLocaleDateString()}</b></div>
      </div>
      <div class="actions">
        <button onclick={() => api.openInstanceFolder(id)}><Icon name="folder" size={16} /> Open folder</button>
        <button onclick={repair} disabled={inst.busy}><Icon name="wrench" size={16} /> Verify & repair files</button>
        <button onclick={() => { cloneName = `${inst!.config.name} (copy)`; cloneOpen = true; }}><Icon name="copy" size={16} /> Copy</button>
        <button onclick={() => (serverOpen = true)}><Icon name="server" size={16} /> Make a server</button>
        <button onclick={() => (exportOpen = true)}><Icon name="upload" size={16} /> Export as modpack</button>
        <button class="danger-ghost" onclick={() => (deleteOpen = true)}><Icon name="trash" size={16} /> Delete</button>
      </div>
      <div class="muted path">{inst.game_dir}</div>
      <PackPanel {id} running={gs?.state === "running"} />
    {:else if current === "content"}
      <ContentTab {id} name={inst.config.name} vanilla={inst.config.loader.type === "vanilla"} />
    {:else if current === "worlds"}
      <WorldsTab {id} running={gs?.state === "running"} />
    {:else if current === "screenshots"}
      <ScreenshotsTab {id} />
    {:else if current === "servers"}
      <ServersTab {id} running={gs?.state === "running"} />
    {:else if current === "settings"}
      <div class="settings">
        <section class="card pad">
          <h3>General</h3>
          <div class="cols">
            <label class="field"><span>Name</span><input bind:value={form.name} oninput={() => (dirty = true)} /></label>
            <label class="field"><span>Category</span><input bind:value={form.category} oninput={() => (dirty = true)} placeholder="None" /></label>
          </div>
          <div class="field">
            <span>Icon</span>
            <div class="iconpick">
              <div class="swatches">
                {#each Object.entries(palettes) as [key, [a, b]]}
                  <button style="background:linear-gradient(145deg,{a},{b})" class={["swatch", { sel: iconParts.palette === key }]} onclick={() => pickPalette(key)} aria-label={key} title={key}></button>
                {/each}
              </div>
              <div class="glyphs">
                <button class={["glyph", "letters", { sel: !iconParts.glyph && !inst.config.icon?.startsWith("custom:") }]} onclick={() => pickGlyph(null)} title="Initials">Aa</button>
                {#each glyphs as g}
                  <button class={["glyph", { sel: iconParts.glyph === g }]} onclick={() => pickGlyph(g)} title={g} aria-label={g}><Icon name={g} size={18} /></button>
                {/each}
              </div>
              <div class="iconbtns">
                <button class="chip" onclick={chooseImage}><Icon name="folder" size={13} /> Choose image…</button>
                <button class="chip" onclick={() => setIcon("")}>Reset</button>
              </div>
            </div>
          </div>
          <label class="field"><span>Notes</span><textarea rows="3" bind:value={form.notes} oninput={() => (dirty = true)}></textarea></label>
        </section>
        <section class="card pad">
          <h3>Java & memory</h3>
          <div class="cols">
            <label class="field"><span>Maximum memory (MB)</span><input type="number" min="512" step="256" bind:value={form.maxMem} oninput={() => (dirty = true)} placeholder="Default ({app.settings?.default_max_memory_mb})" /></label>
            <label class="field"><span>Minimum memory (MB)</span><input type="number" min="0" step="256" bind:value={form.minMem} oninput={() => (dirty = true)} placeholder="JVM default" /></label>
          </div>
          {#if packMemory}
            <div class="rec small">
              <span>The modpack recommends <b>{packMemory.toLocaleString()} MB</b> as maximum memory.</span>
              {#if form.maxMem?.toString() !== String(packMemory)}<button class="sm" onclick={() => { form.maxMem = String(packMemory); dirty = true; }}>Use it</button>{:else}<span class="muted">In use.</span>{/if}
            </div>
          {/if}
          <div class="field">
            <span>Java</span>
            <div class="javapick">
              <select bind:value={form.javaPath} onchange={() => (dirty = true)} aria-label="Java for this instance">
                <option value="">Automatic (recommended)</option>
                {#each javas as j}<option value={j.path}>Java {j.major} · {j.vendor} {j.version}{j.managed ? " (by Cinder)" : ""}</option>{/each}
                {#if form.javaPath && !javas.some((j) => j.path === form.javaPath)}<option value={form.javaPath}>{form.javaPath}</option>{/if}
              </select>
              <button onclick={browseJava}><Icon name="folder" size={14} /> Browse…</button>
            </div>
            <span class="muted small">Get other versions in Settings → Java.</span>
          </div>
          <label class="field"><span>Extra JVM arguments</span><input bind:value={form.jvmArgs} oninput={() => (dirty = true)} placeholder="e.g. -XX:+UseZGC" spellcheck="false" /></label>
          {#if app.settings?.jvm_args}<p class="muted small">Added after the global arguments: <span class="mono">{app.settings.jvm_args}</span></p>{/if}
        </section>
        <section class="card pad">
          <h3>Window</h3>
          <div class="cols">
            <label class="field"><span>Width</span><input type="number" min="0" bind:value={form.width} oninput={() => (dirty = true)} placeholder="Game default" /></label>
            <label class="field"><span>Height</span><input type="number" min="0" bind:value={form.height} oninput={() => (dirty = true)} placeholder="Game default" /></label>
          </div>
          <label class="field"><span>Fullscreen</span>
            <select bind:value={form.fullscreen} onchange={() => (dirty = true)}>
              <option value="default">Use global setting ({app.settings?.fullscreen ? "on" : "off"})</option>
              <option value="on">Always fullscreen</option>
              <option value="off">Never fullscreen</option>
            </select>
          </label>
        </section>
        <section class="card pad">
          <h3>Launch commands</h3>
          {#each hooks as hk}
            <div class="field">
              <span class="hookhead">{hk.label}
                <label class="check"><input type="checkbox" bind:checked={form[hk.key].use} onchange={() => (dirty = true)} /> Use global</label>
              </span>
              {#if form[hk.key].use}
                <input disabled value={app.settings?.[hk.global] ?? ""} placeholder="None set in Settings" />
              {:else}
                <input bind:value={form[hk.key].value} oninput={() => (dirty = true)} spellcheck="false" placeholder="Empty: none for this instance" />
              {/if}
            </div>
          {/each}
          <label class="field"><span>Environment variables (added to the global ones)</span>
            <textarea rows="2" bind:value={form.env} oninput={() => (dirty = true)} spellcheck="false" placeholder="KEY=value, one per line"></textarea>
          </label>
        </section>
        <div class={["save-bar", { show: dirty }]}>
          <span>Unsaved changes</span>
          <button class="ghost" onclick={resetForm}>Discard</button>
          <button class="primary" onclick={save}>Save</button>
        </div>
      </div>
    {:else}
      <div class="log-tools">
        <div class="search"><Icon name="search" size={14} /><input bind:value={logFilter} placeholder="Filter log" /></div>
        <label class="check"><input type="checkbox" bind:checked={follow} /> Follow</label>
        <span class="muted small">{logs.length} lines</span>
      </div>
      <div class="log" bind:this={logBox}>
        {#if shownLogs.length === 0}
          <div class="muted">{logs.length ? "No lines match." : "Start the game to see its log here."}</div>
        {/if}
        {#each shownLogs as l, n (n)}
          <div class="line {l.level}">{l.text}</div>
        {/each}
      </div>
    {/if}
  {/if}
</div>

{#if serverOpen}<NewServerDialog instanceId={id} onclose={() => (serverOpen = false)} />{/if}
{#if cloneOpen}
  <Modal title="Copy instance" onclose={() => (cloneOpen = false)} width={420}>
    <p class="muted">Copies worlds, settings, mods and resource packs. Logs are not copied.</p>
    <label class="field"><span>New name</span><input bind:value={cloneName} /></label>
    <div class="modal-actions"><button class="ghost" onclick={() => (cloneOpen = false)}>Cancel</button><button class="primary" onclick={doClone} disabled={!cloneName.trim()}>Copy</button></div>
  </Modal>
{/if}
{#if deleteOpen && inst}
  <Modal title="Delete instance?" onclose={() => (deleteOpen = false)} width={440}>
    <p>“{inst.config.name}” will be permanently deleted, with its worlds, world backups, mods, screenshots and settings. This can't be undone.</p>
    <div class="modal-actions"><button class="ghost" onclick={() => (deleteOpen = false)}>Cancel</button><button class="danger" onclick={doDelete}>Delete permanently</button></div>
  </Modal>
{/if}

{#if exportOpen && inst}
  <ExportDialog {id} name={inst.config.name} onclose={() => (exportOpen = false)} />
{/if}

<style>
  .rec {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .javapick {
    display: flex;
    gap: 8px;
  }
  .javapick select {
    flex: 1;
    min-width: 0;
  }
  .back {
    margin-bottom: 14px;
  }
  .iconpick {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .glyphs {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }
  .glyph {
    width: 36px;
    height: 36px;
    padding: 0;
    justify-content: center;
    background: var(--surface-0);
  }
  .glyph.letters {
    font-weight: 700;
    font-size: 13px;
  }
  .glyph.sel {
    border-color: var(--accent);
    color: var(--accent);
    background: var(--accent-soft);
  }
  .iconbtns {
    display: flex;
    gap: 6px;
  }
  .hookhead {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .hookhead .check {
    font-weight: 400;
  }
  .mono {
    font-family: var(--mono);
  }
  .head {
    display: flex;
    align-items: center;
    gap: 20px;
  }
  .title {
    flex: 1;
    min-width: 0;
  }
  h1 {
    margin: 0 0 4px;
    font-size: 26px;
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .star {
    border: 0;
    background: transparent;
    color: var(--text-faint);
    padding: 2px;
  }
  .star.on {
    color: #facc15;
  }
  .busy {
    display: inline-flex;
    gap: 4px;
    align-items: center;
    margin-left: 10px;
    color: var(--accent);
    font-size: 12px;
  }
  .banner {
    margin-top: 16px;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px;
    border-radius: var(--radius-sm);
    background: rgba(239, 68, 68, 0.1);
    border: 1px solid rgba(239, 68, 68, 0.35);
    font-size: 13px;
  }
  .tabs {
    display: flex;
    gap: 4px;
    margin: 22px 0 16px;
    border-bottom: 1px solid var(--border);
  }
  .tabs button {
    border: 0;
    background: transparent;
    color: var(--text-dim);
    padding: 10px 14px;
    border-radius: 0;
    border-bottom: 2px solid transparent;
    margin-bottom: -1px;
  }
  .tabs button.active {
    color: var(--text);
    border-bottom-color: var(--accent);
  }
  .stats {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 10px;
  }
  .stat {
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 16px;
    font-size: 12px;
  }
  .statlink {
    all: unset;
    cursor: pointer;
    display: flex;
    flex-direction: column;
    gap: 4px;
    padding: 14px 16px;
    font-size: 12px;
    background: var(--surface-1);
    border: 1px solid var(--border);
    border-radius: var(--radius);
  }
  .statlink:hover {
    border-color: var(--border-strong);
  }
  .stat b {
    font-size: 18px;
  }
  .actions {
    display: flex;
    gap: 8px;
    margin: 16px 0 10px;
    flex-wrap: wrap;
  }
  .path {
    font-size: 12px;
    font-family: var(--mono);
  }
  .settings {
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding-bottom: 70px;
  }
  .settings section {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .swatches {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
  }
  .swatch {
    width: 28px;
    height: 28px;
    border-radius: var(--radius-sm);
    border: 2px solid transparent;
    padding: 0;
  }
  .swatch.sel {
    border-color: var(--text);
  }
  .save-bar {
    position: fixed;
    left: 50%;
    bottom: 20px;
    transform: translate(-50%, 120px);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 12px 10px 18px;
    background: var(--surface-2);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: 0 12px 40px rgba(0, 0, 0, 0.5);
    transition: transform 0.2s cubic-bezier(0.2, 0.9, 0.3, 1.1);
    z-index: 20;
  }
  .save-bar.show {
    transform: translate(-50%, 0);
  }
  .log-tools {
    display: flex;
    align-items: center;
    gap: 12px;
    margin-bottom: 8px;
  }
  .log-tools .search {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    background: var(--surface-1);
    color: var(--text-dim);
    width: 280px;
  }
  .log-tools input {
    border: 0;
    background: transparent;
    padding: 7px 0;
    flex: 1;
  }
  .small {
    font-size: 12px;
  }
  .log {
    height: calc(100vh - 330px);
    min-height: 240px;
    overflow: auto;
    background: #0a0c10;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 10px 12px;
    font-family: var(--mono);
    font-size: 12px;
    line-height: 1.55;
  }
  .line {
    white-space: pre-wrap;
    word-break: break-word;
    content-visibility: auto;
    contain-intrinsic-size: auto 18px;
  }
  .line.warn {
    color: #fcd34d;
  }
  .line.error {
    color: #fca5a5;
  }
  .line.debug {
    color: var(--text-faint);
  }
  .modal-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 16px;
  }
  .pad {
    padding: 16px 18px;
  }
</style>
