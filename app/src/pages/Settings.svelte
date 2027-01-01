<script lang="ts">
  import { untrack } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import Updates from "../components/Updates.svelte";
  import DataFolder from "../components/DataFolder.svelte";
  import Icon from "../components/Icon.svelte";
  import { api, CURSEFORGE_APPLY_URL, CURSEFORGE_READY, errorText, type JavaRelease, type JavaView, type Settings } from "../lib/api";
  import { app, kickTasks, toast } from "../lib/store.svelte";
  import { accents, tones } from "../lib/theme";

  type Tab = "appearance" | "game" | "java" | "launch" | "downloads" | "services" | "about";
  const tabs: { id: Tab; label: string; icon: string }[] = [
    { id: "appearance", label: "Appearance", icon: "palette" },
    { id: "game", label: "Game", icon: "gamepad" },
    { id: "java", label: "Java", icon: "cup" },
    { id: "launch", label: "Launching", icon: "rocket" },
    { id: "downloads", label: "Downloads", icon: "download" },
    { id: "services", label: "Services", icon: "key" },
    { id: "about", label: "About", icon: "info" },
  ];
  let tab = $state<Tab>((sessionStorage.getItem("settings-tab") as Tab) || "appearance");
  $effect(() => sessionStorage.setItem("settings-tab", tab));

  // ---- autosave ----
  // Every change applies at once (appearance previews live) and is saved
  // 400 ms after the last edit. The backend validates and may adjust values.
  let form = $state<Settings>({ ...app.settings! });
  const startConcurrency = app.settings!.max_concurrent_downloads;
  let status = $state<"saved" | "saving" | "error">("saved");
  let timer: ReturnType<typeof setTimeout> | undefined;
  let first = true;

  function clean(s: Settings): Settings | null {
    // An emptied number box gives null: wait until it holds a number again.
    for (const [k, v] of Object.entries(s)) if (typeof app.settings![k as keyof Settings] === "number" && !Number.isFinite(v)) return null;
    return s;
  }
  $effect(() => {
    const snap = JSON.parse(JSON.stringify(form)) as Settings;
    if (first) {
      first = false;
      return;
    }
    untrack(() => {
      const s = clean(snap);
      if (!s) return;
      app.settings = s;
      status = "saving";
      clearTimeout(timer);
      timer = setTimeout(persist, 400);
    });
  });
  async function persist() {
    try {
      const saved = await api.saveSettings($state.snapshot(form));
      app.settings = saved;
      status = "saved";
    } catch (e) {
      status = "error";
      toast(errorText(e), "error");
    }
  }
  /** Take values the backend changed outside the form (background import). */
  function adopt(s: Settings) {
    app.settings = s;
    first = true;
    form = { ...s };
  }

  // ---- appearance ----
  const customAccent = $derived(!accents.some((a) => a.color === form.accent));
  function resetAppearance() {
    Object.assign(form, { accent: "#ff7a33", tone: "warm", density: "comfortable", radius: 14, font_scale: 100, reduce_motion: false });
  }

  let importing = $state(false);
  const bgKind = $derived.by(() => {
    const n = form.background;
    if (!n) return null;
    return /\.(mp4|webm)$/i.test(n) ? "Video" : /\.gif$/i.test(n) ? "GIF" : "Image";
  });
  async function importBackground() {
    const path = await open({ multiple: false, filters: [{ name: "Videos, GIFs and images", extensions: ["mp4", "webm", "gif", "png", "jpg", "jpeg", "webp"] }] });
    if (typeof path !== "string") return;
    importing = true;
    try {
      adopt(await api.setBackground(path));
      if (form.background_opacity === 0) form.background_opacity = 0.35;
      toast("Background set", "success", 2500);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      importing = false;
    }
  }
  async function removeBackground() {
    try {
      adopt(await api.clearBackground());
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  // ---- Java ----
  let java = $state<JavaView[] | null>(null);
  let scanning = $state(false);
  let scanMs = $state(0);
  async function scan() {
    scanning = true;
    const t = performance.now();
    try {
      java = await api.javaList();
      scanMs = performance.now() - t;
    } finally {
      scanning = false;
    }
  }
  $effect(() => {
    if (tab === "java" && java === null) untrack(scan);
    if (tab === "java" && releases === null) untrack(loadReleases);
  });
  let releases = $state<JavaRelease[] | null>(null);
  let releasesError = $state("");
  let major = $state(21);
  let removing = $state("");
  // From the task list, so it's still right after leaving this page.
  const installing = $derived(app.tasks.some((t) => t.state === "running" && t.title === `Java ${major}`));
  const own = $derived(java?.find((j) => j.managed && new RegExp(`[\\\\/]temurin-${major}[\\\\/]`).test(j.path)));
  async function loadReleases() {
    releasesError = "";
    try {
      releases = await api.javaReleases();
      if (!releases.some((r) => r.major === major)) major = (releases.find((r) => r.lts) ?? releases[0])?.major ?? major;
    } catch (e) {
      releasesError = errorText(e);
    }
  }
  async function installJava() {
    const m = major;
    try {
      const p = api.javaInstall(m);
      kickTasks();
      await p;
      toast(`Java ${m} is installed. You can now choose it for all instances or for a single one.`, "success", 6000);
      await scan();
    } catch (e) {
      toast(errorText(e), "error", 8000);
    }
  }
  async function removeJava(j: JavaView) {
    removing = j.path;
    try {
      await api.javaRemove(j.path);
      toast(`Java ${j.major} was removed.`, "success");
      await scan();
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      removing = "";
    }
  }
  async function browseJava() {
    const path = await open({ multiple: false, filters: [{ name: "Java", extensions: navigator.userAgent.includes("Windows") ? ["exe"] : ["*"] }] });
    if (typeof path === "string") form.java_path = path;
  }
  const g1Flags = "-XX:+UseG1GC -XX:+ParallelRefProcEnabled -XX:MaxGCPauseMillis=50 -XX:+UnlockExperimentalVMOptions -XX:G1NewSizePercent=20 -XX:G1ReservePercent=20 -XX:G1HeapRegionSize=32M";
  const memGb = (mb: number) => (mb / 1024).toFixed(mb % 1024 ? 1 : 0);

  // ---- downloads ----
  const speedMb = {
    get value() {
      return form.speed_limit_kbps ? +(form.speed_limit_kbps / 1024).toFixed(1) : 0;
    },
    set value(v: number) {
      form.speed_limit_kbps = v > 0 ? Math.max(128, Math.round(v * 1024)) : 0;
    },
  };

  // ---- CurseForge key: kept in the system keyring by the backend, never shown back ----
  let cf = $state<{ has_key: boolean; from_env: boolean } | null>(null);
  let cfInput = $state("");
  let cfBusy = $state(false);
  api.curseforgeStatus().then((s) => (cf = s)).catch(() => {});
  async function saveCfKey(clear = false) {
    cfBusy = true;
    try {
      await api.setCurseforgeKey(clear ? "" : cfInput);
      cfInput = "";
      cf = await api.curseforgeStatus();
      toast(clear ? "CurseForge key removed." : "CurseForge key checked and saved.", "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      cfBusy = false;
    }
  }

  const isWindows = navigator.userAgent.includes("Windows");
  const v = (name: string) => (isWindows ? `%${name}%` : `$${name}`);
</script>

<div class="page settings">
  <aside class="side">
    <h1>Settings</h1>
    <nav>
      {#each tabs as t}
        <button class={["tab", { active: tab === t.id }]} onclick={() => (tab = t.id)}><Icon name={t.icon} size={16} /> {t.label}</button>
      {/each}
    </nav>
    <div class={["status", status]}>
      {#if status === "saving"}<Icon name="spinner" size={13} /> Saving…{:else if status === "error"}<Icon name="alert" size={13} /> Not saved{:else}<Icon name="check" size={13} /> All changes saved{/if}
    </div>
  </aside>

  <div class="body">
    {#if tab === "appearance"}
      <section class="card pad">
        <div class="row"><h3>Accent colour</h3><button class="ghost sm" onclick={resetAppearance}>Reset appearance</button></div>
        <div class="accents">
          {#each accents as a}
            <button class={["acc", { sel: form.accent === a.color }]} style="--c:{a.color}" onclick={() => (form.accent = a.color)} title={a.name}>
              <span class="dot"></span>{a.name}
            </button>
          {/each}
          <label class={["acc", "custom", { sel: customAccent }]} title="Any colour">
            <input type="color" bind:value={form.accent} />
            <span class="dot" style="--c:{form.accent}"></span>Custom
          </label>
        </div>
      </section>

      <section class="card pad">
        <h3>Background tone</h3>
        <div class="tones">
          {#each Object.entries(tones) as [key, t]}
            <button class={["tone", { sel: form.tone === key }]} onclick={() => (form.tone = key as Settings["tone"])}>
              <span class="swatch" style="background:{t.surfaces[0]};border-color:{t.borders[1]}">
                <span style="background:{t.surfaces[2]}"></span>
                <span style="background:{form.accent}"></span>
              </span>
              {t.label}
            </button>
          {/each}
        </div>
      </section>

      <section class="card pad">
        <h3>Layout</h3>
        <div class="cols">
          <label class="field"><span>Interface size ({form.font_scale}%)</span>
            <input type="range" min="85" max="130" step="5" bind:value={form.font_scale} />
          </label>
          <label class="field"><span>Corner roundness ({form.radius} px)</span>
            <input type="range" min="0" max="24" bind:value={form.radius} />
          </label>
        </div>
        <div class="field">
          <span>Spacing</span>
          <div class="seg">
            <button class={[{ on: form.density === "comfortable" }]} onclick={() => (form.density = "comfortable")}>Comfortable</button>
            <button class={[{ on: form.density === "compact" }]} onclick={() => (form.density = "compact")}>Compact</button>
          </div>
        </div>
        <label class="check"><input type="checkbox" bind:checked={form.reduce_motion} /> Reduce motion (no animations or transitions)</label>
      </section>

      <section class="card pad">
        <h3>Background</h3>
        <div class="bg-row">
          <div class="bg-info">
            {#if bgKind}
              <b>{bgKind}</b><span class="muted small">Plays behind the launcher, muted and looping. Paused while the window is minimised.</span>
            {:else}
              <b>None</b><span class="muted small">Import an MP4 or WebM video, a GIF, or an image (up to 512 MB). The launcher keeps its own copy.</span>
            {/if}
          </div>
          <button onclick={importBackground} disabled={importing}><Icon name={importing ? "spinner" : "folder"} size={14} /> {importing ? "Importing…" : bgKind ? "Replace…" : "Import…"}</button>
          {#if bgKind}<button class="danger-ghost" onclick={removeBackground}><Icon name="trash" size={14} /> Remove</button>{/if}
        </div>
        {#if bgKind}
          <div class="cols">
            <label class="field"><span>Visibility ({Math.round(form.background_opacity * 100)}%)</span>
              <input type="range" min="0" max="1" step="0.01" bind:value={form.background_opacity} />
            </label>
            <label class="field"><span>Blur ({form.background_blur} px)</span>
              <input type="range" min="0" max="40" bind:value={form.background_blur} />
            </label>
          </div>
        {/if}
      </section>
    {:else if tab === "game"}
      <section class="card pad">
        <h3>Game window</h3>
        <p class="muted small">Defaults for every instance. An instance's own settings win.</p>
        <div class="cols3">
          <label class="field"><span>Width</span><input type="number" min="0" bind:value={form.game_width} placeholder="Game default" /></label>
          <label class="field"><span>Height</span><input type="number" min="0" bind:value={form.game_height} placeholder="Game default" /></label>
          <div class="field"><span>Presets</span>
            <div class="presets">
              <button class="chip" onclick={() => ((form.game_width = 0), (form.game_height = 0))}>Default</button>
              <button class="chip" onclick={() => ((form.game_width = 1280), (form.game_height = 720))}>720p</button>
              <button class="chip" onclick={() => ((form.game_width = 1920), (form.game_height = 1080))}>1080p</button>
            </div>
          </div>
        </div>
        <label class="check"><input type="checkbox" bind:checked={form.fullscreen} /> Start in fullscreen</label>
      </section>
      <section class="card pad">
        <h3>Instances</h3>
        <label class="field"><span>Offline player name</span><input bind:value={form.offline_name} maxlength="16" /></label>
        <label class="check"><input type="checkbox" bind:checked={form.show_snapshots} /> Show snapshots and old versions when creating instances</label>
        <div class="field">
          <span>Library layout</span>
          <div class="seg">
            <button class={[{ on: form.library_view === "grid" }]} onclick={() => (form.library_view = "grid")}><Icon name="grid" size={14} /> Grid</button>
            <button class={[{ on: form.library_view === "list" }]} onclick={() => (form.library_view = "list")}><Icon name="list" size={14} /> List</button>
          </div>
        </div>
      </section>
    {:else if tab === "java"}
      <section class="card pad">
        <h3>Memory</h3>
        <label class="field"><span>Maximum memory: {memGb(form.default_max_memory_mb)} GB</span>
          <input type="range" min="1024" max="16384" step="512" bind:value={form.default_max_memory_mb} />
        </label>
        <div class="cols">
          <label class="field"><span>Maximum (MB, exact)</span><input type="number" min="512" step="256" bind:value={form.default_max_memory_mb} /></label>
          <label class="field"><span>Minimum (MB, 0 = let Java decide)</span><input type="number" min="0" step="256" bind:value={form.default_min_memory_mb} /></label>
        </div>
        <p class="muted small">Modded instances usually want 4–8 GB. More than that rarely helps and can make pauses longer.</p>
      </section>

      <section class="card pad">
        <h3>Java runtime</h3>
        <label class="field"><span>Java for all instances</span>
          <select bind:value={form.java_path}>
            <option value="">Automatic: the version each Minecraft release needs (recommended)</option>
            {#each java ?? [] as j}
              <option value={j.path}>Java {j.major} · {j.vendor} {j.version}{j.managed ? " (by Cinder)" : ""}</option>
            {/each}
            {#if form.java_path && !java?.some((j) => j.path === form.java_path)}<option value={form.java_path}>{form.java_path}</option>{/if}
          </select>
        </label>
        <div class="row-start">
          <button class="sm" onclick={browseJava}><Icon name="folder" size={13} /> Browse…</button>
          <button class="ghost sm" onclick={scan} disabled={scanning}><Icon name={scanning ? "spinner" : "search"} size={13} /> Rescan</button>
          {#if java}<span class="muted small">{java.length} found in {scanMs.toFixed(0)} ms</span>{/if}
        </div>
        <p class="muted small">If the chosen Java is too old for a version, that version uses the automatic one instead. An instance's own Java always wins.</p>
      </section>

      <section class="card pad">
        <h3>Download Java</h3>
        {#if releasesError}
          <p class="muted small">{releasesError}</p>
          <div class="row-start"><button class="sm" onclick={loadReleases}>Try again</button></div>
        {:else}
          <div class="getjava">
            <select bind:value={major} disabled={!releases} aria-label="Java version">
              {#if !releases}<option value={major}>Loading versions…</option>{/if}
              {#each releases ?? [] as r}<option value={r.major}>Java {r.major}{r.lts ? " (long-term support)" : ""}</option>{/each}
            </select>
            <button class="primary" disabled={!releases || installing} onclick={installJava}>
              <Icon name={installing ? "spinner" : "download"} size={14} /> {installing ? "Installing…" : own ? "Update" : "Install"}
            </button>
          </div>
          <p class="muted small">
            {own ? `Installed: ${own.version}. Update gets the newest build. ` : ""}Free Eclipse Temurin builds from Adoptium, kept in Cinder's
            data folder. You don't need this to play: Cinder gets the right Java for each Minecraft version by itself.
          </p>
        {/if}
      </section>

      <section class="card pad">
        <h3>JVM arguments</h3>
        <textarea rows="3" bind:value={form.jvm_args} spellcheck="false" placeholder="Added to every instance, e.g. -XX:+UseG1GC"></textarea>
        <div class="row-start">
          <button class="chip" onclick={() => (form.jvm_args = g1Flags)}>Use tuned G1 flags</button>
          {#if form.jvm_args}<button class="chip" onclick={() => (form.jvm_args = "")}>Clear</button>{/if}
        </div>
        <p class="muted small">Don't put -Xmx or -Xms here; use the memory settings above.</p>
      </section>

      {#if java?.length}
        <section class="card pad">
          <h3>Installed Java</h3>
          <div class="java">
            {#each java as j}
              <div class="jrow">
                <span class="major">Java {j.major}</span>
                <span class="muted">{j.vendor} · {j.version} · {j.arch}</span>
                {#if j.managed}
                  <span class="tag">By Cinder</span>
                  <button class="sm danger-ghost rm" disabled={!!removing} onclick={() => removeJava(j)}><Icon name={removing === j.path ? "spinner" : "trash"} size={13} /> Remove</button>
                {/if}
                <span class="path">{j.path}</span>
              </div>
            {/each}
          </div>
        </section>
      {/if}
    {:else if tab === "launch"}
      <section class="card pad">
        <h3>While a game is running</h3>
        <label class="field"><span>Launcher window</span>
          <select bind:value={form.on_launch}>
            <option value="keep">Stay open</option>
            <option value="minimize">Minimize, restore when the game closes</option>
            <option value="hide">Hide, show again when the game closes</option>
          </select>
        </label>
        <label class="check"><input type="checkbox" bind:checked={form.open_logs_on_launch} /> Show the game log when a game starts</label>
      </section>

      <section class="card pad">
        <h3>Commands</h3>
        <p class="muted small">Used by every instance unless it sets its own. Commands run in the instance's game folder through {isWindows ? "cmd" : "sh"}.</p>
        <label class="field"><span>Pre-launch command (runs before the game; a failure stops the launch)</span>
          <input bind:value={form.pre_launch} spellcheck="false" placeholder={isWindows ? "e.g. backup.bat" : "e.g. ./backup.sh"} />
        </label>
        <label class="field"><span>Wrapper command (Java runs through it)</span>
          <input bind:value={form.wrapper} spellcheck="false" placeholder={isWindows ? "Rarely needed on Windows" : "e.g. gamemoderun or prime-run"} />
        </label>
        <label class="field"><span>Post-exit command (runs after the game closes)</span>
          <input bind:value={form.post_exit} spellcheck="false" />
        </label>
        <p class="muted small">
          Available to commands: <span class="mono">{v("INST_NAME")} {v("INST_ID")} {v("INST_DIR")} {v("INST_MC_DIR")} {v("INST_MC_VER")} {v("INST_LOADER")} {v("INST_JAVA")}</span>. Their output appears in the instance's log.
        </p>
      </section>

      <section class="card pad">
        <h3>Environment variables</h3>
        <textarea rows="3" bind:value={form.env} spellcheck="false" placeholder={"KEY=value, one per line\n# lines starting with # are ignored"}></textarea>
      </section>
    {:else if tab === "downloads"}
      <section class="card pad">
        <h3>Speed</h3>
        <label class="field"><span>Simultaneous downloads ({form.max_concurrent_downloads})</span>
          <input type="range" min="1" max="64" bind:value={form.max_concurrent_downloads} />
        </label>
        {#if form.max_concurrent_downloads !== startConcurrency}<p class="muted small">Applies after restarting the launcher.</p>{/if}
        <label class="field"><span>Speed limit in MB/s (0 = unlimited)</span>
          <input type="number" min="0" step="0.5" bind:value={speedMb.value} />
        </label>
        <p class="muted small">{form.speed_limit_kbps ? `Downloads share ${speedMb.value} MB/s. Takes effect immediately, also for running downloads.` : "No limit."}</p>
      </section>
    {:else if tab === "services"}
      <section class="card pad">
        <h3 class={{ off: !CURSEFORGE_READY }}>CurseForge{#if !CURSEFORGE_READY}<span class="soon">Coming soon</span>{/if}</h3>
        {#if !CURSEFORGE_READY}
          <p class="muted small off">Mods and modpacks from CurseForge, once they approve Cinder. Modrinth works now and needs no setup.</p>
        {:else if cf?.from_env}
          <p class="muted small">Using the key from the LAUNCHER_CURSEFORGE_API_KEY environment variable.</p>
        {:else}
          <p class="muted small">
            CurseForge needs its own API key, and a key only works once CurseForge has approved your application. Apply with their
            form, wait for their email, then paste the key here. It's checked, then kept in the system credential store, not in a
            file. Modrinth needs no key.
          </p>
          <div class="keyrow">
            <input type="password" bind:value={cfInput} placeholder={cf?.has_key ? "A key is saved. Paste a new one to replace it" : "Paste your API key"} spellcheck="false" autocomplete="off" />
            <button class="primary" disabled={cfBusy || !cfInput.trim()} onclick={() => saveCfKey()}>{#if cfBusy}<Icon name="spinner" size={14} />{/if} Save key</button>
            {#if cf?.has_key}<button disabled={cfBusy} onclick={() => saveCfKey(true)}>Remove</button>{/if}
            <button class="ghost" onclick={() => api.openUrl(CURSEFORGE_APPLY_URL)}><Icon name="external" size={14} /> Apply for a key</button>
          </div>
        {/if}
      </section>
    {:else}
      <section class="card pad about">
        <img src="/logo-mark.svg" alt="" width="56" height="56" />
        <div>
          <h3>Cinder Launcher {app.info?.version}</h3>
          <p class="muted small">{app.info?.ready_ms ? `Started in ${app.info.ready_ms} ms. ` : ""}Free software under the MIT or Apache-2.0 licence.</p>
          <div class="row-start"><button class="sm" onclick={() => (app.tourOpen = true)}><Icon name="compass" size={13} /> Show the tour again</button></div>
        </div>
      </section>
      <Updates bind:auto={form.check_updates} />
      <DataFolder />
      <section class="card pad">
        <h3>Links</h3>
        <div class="row-start">
          <button class="sm" onclick={() => api.openUrl("https://github.com/0Melwin0/cinder-launcher")}><Icon name="external" size={13} /> Source code</button>
          <button class="sm" onclick={() => api.openUrl("https://github.com/0Melwin0/cinder-launcher/issues")}><Icon name="external" size={13} /> Report a problem</button>
        </div>
      </section>
    {/if}
  </div>
</div>

<style>
  .settings {
    display: grid;
    grid-template-columns: 220px minmax(0, 760px);
    gap: 24px;
    align-items: start;
  }
  .side {
    position: sticky;
    top: 0;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h1 {
    font-size: 22px;
    margin: 0 0 4px;
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .tab {
    background: transparent;
    border-color: transparent;
    color: var(--text-dim);
    justify-content: flex-start;
  }
  .tab.active {
    background: var(--accent-soft);
    color: var(--accent);
  }
  .status {
    font-size: 12px;
    color: var(--text-faint);
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 0 14px;
  }
  .status.error {
    color: #fca5a5;
  }
  .body {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  section {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h3 {
    margin: 0;
    font-size: 14px;
  }
  .pad {
    padding: 16px 18px;
  }
  .cols {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .cols3 {
    display: grid;
    grid-template-columns: 1fr 1fr 1.4fr;
    gap: 12px;
  }
  .small {
    font-size: 12px;
    margin: 0;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
  }
  .row-start {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .presets {
    display: flex;
    gap: 6px;
  }
  .accents {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }
  .acc {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    padding: 6px 12px 6px 8px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-0);
    font-size: 13px;
    cursor: pointer;
  }
  .acc.sel {
    border-color: var(--text-dim);
    background: var(--surface-2);
  }
  .dot {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: var(--c);
    box-shadow: 0 0 10px color-mix(in srgb, var(--c) 60%, transparent);
  }
  .custom {
    position: relative;
  }
  .custom input {
    position: absolute;
    inset: 0;
    opacity: 0;
    cursor: pointer;
    width: 100%;
    height: 100%;
    padding: 0;
  }
  .tones {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: 10px;
  }
  .tone {
    flex-direction: column;
    gap: 8px;
    padding: 10px;
    background: var(--surface-0);
    font-size: 13px;
  }
  .tone.sel {
    border-color: var(--accent);
  }
  .swatch {
    width: 100%;
    height: 54px;
    border-radius: var(--radius-sm);
    border: 1px solid;
    display: flex;
    align-items: flex-end;
    gap: 6px;
    padding: 8px;
  }
  .swatch span {
    height: 10px;
    border-radius: 4px;
  }
  .swatch span:first-child {
    flex: 1;
  }
  .swatch span:last-child {
    width: 22px;
  }
  .seg {
    display: inline-flex;
    gap: 2px;
    padding: 3px;
    border-radius: var(--radius-sm);
    background: var(--surface-0);
    border: 1px solid var(--border);
    width: max-content;
  }
  .seg button {
    background: transparent;
    border-color: transparent;
    padding: 6px 12px;
    color: var(--text-dim);
  }
  .seg button.on {
    background: var(--surface-2);
    color: var(--text);
  }
  .bg-row {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .bg-info {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  .java {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .jrow {
    display: grid;
    grid-template-columns: 70px auto auto 1fr;
    gap: 4px 12px;
    align-items: center;
    padding: 8px 10px;
    border-radius: var(--radius-sm);
    background: var(--surface-0);
    font-size: 13px;
  }
  .rm {
    justify-self: end;
  }
  .getjava {
    display: flex;
    gap: 8px;
  }
  .getjava select {
    flex: 1;
  }
  .major {
    font-weight: 650;
  }
  .path {
    grid-column: 1 / -1;
    font-family: var(--mono);
    font-size: 11px;
    color: var(--text-faint);
  }
  .tag {
    font-size: 11px;
    padding: 1px 7px;
    border-radius: 6px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .mono {
    font-family: var(--mono);
  }
  .keyrow {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .keyrow input {
    flex: 1;
    min-width: 240px;
  }
  .about {
    flex-direction: row;
    align-items: center;
    gap: 16px;
  }
  .about p {
    margin-top: 4px;
  }
</style>
