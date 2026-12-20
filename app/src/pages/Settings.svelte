<script lang="ts">
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "../components/Icon.svelte";
  import { api, errorText, type JavaView, type Settings } from "../lib/api";
  import { app, toast } from "../lib/store.svelte";

  let form = $state<Settings>({ ...app.settings! });
  let java = $state<JavaView[] | null>(null);
  let scanning = $state(false);
  let scanMs = $state(0);
  const restartNeeded = $derived(form.max_concurrent_downloads !== app.settings?.max_concurrent_downloads);

  async function save() {
    try {
      // Appearance is saved on its own (live), so take its current values.
      const { background, background_opacity, background_blur } = app.settings!;
      app.settings = await api.saveSettings({ ...$state.snapshot(form), background, background_opacity, background_blur });
      form = { ...app.settings };
      toast(restartNeeded ? "Saved. Download concurrency applies after a restart." : "Settings saved", "success", 3000);
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  // ---- background ----
  let importing = $state(false);
  const bgKind = $derived.by(() => {
    const n = app.settings?.background ?? "";
    if (!n) return null;
    return /\.(mp4|webm)$/i.test(n) ? "Video" : /\.gif$/i.test(n) ? "GIF" : "Image";
  });

  async function importBackground() {
    const path = await open({
      multiple: false,
      filters: [{ name: "Videos, GIFs and images", extensions: ["mp4", "webm", "gif", "png", "jpg", "jpeg", "webp"] }],
    });
    if (typeof path !== "string") return;
    importing = true;
    try {
      app.settings = await api.setBackground(path);
      if (app.settings.background_opacity === 0) await setAppearance({ background_opacity: 0.35 });
      toast("Background set", "success", 2500);
    } catch (e) {
      toast(errorText(e), "error");
    } finally {
      importing = false;
    }
  }

  async function removeBackground() {
    try {
      app.settings = await api.clearBackground();
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  // Sliders preview live while dragging and save when released.
  function previewAppearance(patch: Partial<Settings>) {
    if (app.settings) Object.assign(app.settings, patch);
  }
  async function setAppearance(patch: Partial<Settings>) {
    if (!app.settings) return;
    try {
      app.settings = await api.saveSettings({ ...$state.snapshot(app.settings), ...patch });
    } catch (e) {
      toast(errorText(e), "error");
    }
  }

  // CurseForge key: stored in the system keyring by the backend, never shown back.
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
    scan();
  });
</script>

<div class="page narrow">
  <h1>Settings</h1>

  <section class="card pad">
    <h3>Game defaults</h3>
    <div class="cols">
      <label class="field"><span>Default maximum memory (MB)</span><input type="number" min="512" step="256" bind:value={form.default_max_memory_mb} /></label>
      <label class="field"><span>Offline player name</span><input bind:value={form.offline_name} maxlength="16" /></label>
    </div>
    <label class="check"><input type="checkbox" bind:checked={form.show_snapshots} /> Show snapshots and old versions when creating instances</label>
  </section>

  <section class="card pad">
    <h3>Downloads</h3>
    <label class="field"><span>Simultaneous downloads ({form.max_concurrent_downloads})</span>
      <input type="range" min="1" max="64" bind:value={form.max_concurrent_downloads} />
    </label>
    {#if restartNeeded}<p class="muted small">Applies after restarting the launcher.</p>{/if}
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
    {#if bgKind && app.settings}
      <div class="cols">
        <label class="field"><span>Visibility ({Math.round(app.settings.background_opacity * 100)}%)</span>
          <input type="range" min="0" max="100" value={Math.round(app.settings.background_opacity * 100)}
            oninput={(e) => previewAppearance({ background_opacity: e.currentTarget.valueAsNumber / 100 })}
            onchange={(e) => setAppearance({ background_opacity: e.currentTarget.valueAsNumber / 100 })} />
        </label>
        <label class="field"><span>Blur ({app.settings.background_blur} px)</span>
          <input type="range" min="0" max="40" value={app.settings.background_blur}
            oninput={(e) => previewAppearance({ background_blur: e.currentTarget.valueAsNumber })}
            onchange={(e) => setAppearance({ background_blur: e.currentTarget.valueAsNumber })} />
        </label>
      </div>
    {/if}
  </section>

  <section class="card pad">
    <h3>Microsoft sign-in</h3>
    <label class="field"><span>Azure application (client) ID</span><input bind:value={form.msa_client_id} placeholder="00000000-0000-0000-0000-000000000000" spellcheck="false" /></label>
    <p class="muted small">Needed to sign in. Register an app in the Azure portal and have it approved by Mojang; the steps are in docs/AUTH_SETUP.md.</p>
  </section>

  <div class="save"><button class="primary" onclick={save}>Save settings</button></div>

  <section class="card pad">
    <h3>CurseForge</h3>
    {#if cf?.from_env}
      <p class="muted small">Using the key from the LAUNCHER_CURSEFORGE_API_KEY environment variable.</p>
    {:else}
      <p class="muted small">
        Browsing CurseForge needs your own API key from the CurseForge for Studios console (keys can't be built into open-source apps).
        It's checked, then kept in the Windows Credential Manager, not in a file. Modrinth needs no key.
      </p>
      <div class="keyrow">
        <input type="password" bind:value={cfInput} placeholder={cf?.has_key ? "A key is saved. Paste a new one to replace it" : "Paste your API key"} spellcheck="false" autocomplete="off" />
        <button class="primary" disabled={cfBusy || !cfInput.trim()} onclick={() => saveCfKey()}>{#if cfBusy}<Icon name="spinner" size={14} />{/if} Save key</button>
        {#if cf?.has_key}<button disabled={cfBusy} onclick={() => saveCfKey(true)}>Remove</button>{/if}
        <button class="ghost" onclick={() => api.openUrl("https://console.curseforge.com/")}><Icon name="external" size={14} /> Get a key</button>
      </div>
    {/if}
  </section>

  <section class="card pad">
    <div class="row">
      <h3>Java installations</h3>
      <button class="ghost sm" onclick={scan} disabled={scanning}><Icon name={scanning ? "spinner" : "search"} size={14} /> Rescan</button>
    </div>
    {#if java === null}
      <p class="muted small">Scanning…</p>
    {:else if java.length === 0}
      <p class="muted small">No Java found. That's fine: the launcher downloads the Java version each Minecraft release needs.</p>
    {:else}
      <div class="java">
        {#each java as j}
          <div class="jrow">
            <span class="major">Java {j.major}</span>
            <span class="muted">{j.vendor} · {j.version} · {j.arch}</span>
            {#if j.managed}<span class="tag">Managed</span>{/if}
            <span class="path">{j.path}</span>
          </div>
        {/each}
      </div>
      <p class="muted small">Found in {scanMs.toFixed(0)} ms.</p>
    {/if}
  </section>

  <section class="card pad">
    <h3>About Cinder Launcher</h3>
    <p class="muted small">Version {app.info?.version} · data folder <span class="mono">{app.info?.data_dir}</span>{app.info?.ready_ms ? ` · started in ${app.info.ready_ms} ms` : ""}</p>
  </section>
</div>

<style>
  .narrow {
    max-width: 760px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  h1 {
    font-size: 22px;
    margin: 0 0 4px;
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
  .small {
    font-size: 12px;
    margin: 0;
  }
  .row {
    display: flex;
    justify-content: space-between;
    align-items: center;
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
  .save {
    display: flex;
    justify-content: flex-end;
  }
  .java {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .jrow {
    display: grid;
    grid-template-columns: 70px auto auto;
    gap: 4px 12px;
    align-items: center;
    padding: 8px 10px;
    border-radius: 8px;
    background: var(--surface-0);
    font-size: 13px;
    justify-content: start;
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
</style>
