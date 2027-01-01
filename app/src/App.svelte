<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "./components/Icon.svelte";
  import Tour from "./components/Tour.svelte";
  import Toasts from "./components/Toasts.svelte";
  import Background from "./components/Background.svelte";
  import NewInstanceDialog from "./components/NewInstanceDialog.svelte";
  import Home from "./pages/Home.svelte";
  import Library from "./pages/Library.svelte";
  import InstancePage from "./pages/InstancePage.svelte";
  import Discover from "./pages/Discover.svelte";
  import Downloads from "./pages/Downloads.svelte";
  import Accounts from "./pages/Accounts.svelte";
  import Servers from "./pages/Servers.svelte";
  import ServerPage from "./pages/ServerPage.svelte";
  import UpdateDialog from "./components/UpdateDialog.svelte";
  import QuitDialog from "./components/QuitDialog.svelte";
  import Skins from "./pages/Skins.svelte";
  import Settings from "./pages/Settings.svelte";
  import { api, errorText } from "./lib/api";
  import { app, go, init, runningCount, type Route } from "./lib/store.svelte";
  import { applyTheme } from "./lib/theme";

  $effect(() => {
    const s = app.settings;
    if (s) applyTheme({ accent: s.accent, tone: s.tone, density: s.density, radius: s.radius, font_scale: s.font_scale, reduce_motion: s.reduce_motion });
  });

  let ready = $state(false);
  let fatal = $state<string | null>(null);

  onMount(async () => {
    try {
      await init();
    } catch (e) {
      fatal = errorText(e);
    }
    ready = true;
    // First start: show the tour once. Saved as seen right away, so no later
    // settings change can bring it back; it can be replayed from Settings.
    if (app.settings && !app.settings.tour_seen) {
      app.tourOpen = true;
      api.saveSettings({ ...app.settings, tour_seen: true }).then((s) => (app.settings = s)).catch(() => {});
    }
    // After the first real paint: show the window and record startup time.
    requestAnimationFrame(() => api.appReady().then((i) => (app.info = i)));
  });

  const nav: { route: Route["name"]; label: string; icon: string }[] = [
    { route: "home", label: "Home", icon: "home" },
    { route: "library", label: "Library", icon: "library" },
    { route: "servers", label: "Servers", icon: "server" },
    { route: "discover", label: "Discover", icon: "compass" },
    { route: "skins", label: "Skins", icon: "shirt" },
    { route: "downloads", label: "Downloads", icon: "download" },
    { route: "accounts", label: "Accounts", icon: "user" },
    { route: "settings", label: "Settings", icon: "settings" },
  ];
  const activeNav = $derived(app.route.name === "instance" ? "library" : app.route.name === "server" ? "servers" : app.route.name);
  const serversUp = $derived(Object.values(app.serverStates).filter((s) => s.phase).length);
  const downloads = $derived(runningCount());
  const defaultAccount = $derived(app.accounts.accounts.find((a) => a.id === app.accounts.default_id));
</script>

<Background />
<div class={["shell", { "has-bg": !!app.settings?.background && (app.settings?.background_opacity ?? 0) > 0 }]} inert={app.tourOpen}>
  <aside>
    <div class="brand"><img class="logo" src="/logo-mark.svg" alt="" />Cinder <span class="sub">Launcher</span></div>
    <nav>
      {#each nav as n}
        <button data-tour={n.route} class={[{ active: activeNav === n.route }]} onclick={() => go({ name: n.route } as Route)}>
          <Icon name={n.icon} size={18} />
          <span>{n.label}</span>
          {#if n.route === "downloads" && downloads}<span class="count">{downloads}</span>{/if}
          {#if n.route === "servers" && serversUp}<span class="count" title="Running">{serversUp}</span>{/if}
          {#if n.route === "library" && app.recent.length}<span class="count dim">{app.recent.length}</span>{/if}
        </button>
      {/each}
    </nav>
    <div class="spacer"></div>
    {#if app.update}
      <button class="update" onclick={() => (app.updateOpen = true)}>
        <Icon name="download" size={16} />
        <div class="who-text"><b>Update available</b><span>Cinder {app.update.version}</span></div>
      </button>
    {/if}
    <button class="who" onclick={() => go({ name: "accounts" })}>
      <div class="avatar">{(defaultAccount?.name ?? (app.accounts.offline_allowed ? app.settings?.offline_name : "?"))?.[0] ?? "?"}</div>
      <div class="who-text">
        <b>{defaultAccount?.name ?? (app.accounts.offline_allowed ? `${app.settings?.offline_name} (offline)` : "Not signed in")}</b>
        <span>{defaultAccount ? "Microsoft account" : "Accounts"}</span>
      </div>
    </button>
  </aside>

  <main>
    {#if fatal}
      <div class="page"><div class="card pad error">Failed to start: {fatal}</div></div>
    {:else if ready}
      {#key app.route.name === "instance" ? `i:${app.route.id}` : app.route.name === "server" ? `s:${app.route.id}` : app.route.name}
        <div class="route">
          {#if app.route.name === "home"}<Home />
          {:else if app.route.name === "library"}<Library />
          {:else if app.route.name === "instance"}<InstancePage id={app.route.id} tab={app.route.tab} />
          {:else if app.route.name === "servers"}<Servers />
          {:else if app.route.name === "server"}<ServerPage id={app.route.id} />
          {:else if app.route.name === "discover"}{#key app.route.instanceId}<Discover instanceId={app.route.instanceId} />{/key}
          {:else if app.route.name === "skins"}<Skins />
          {:else if app.route.name === "downloads"}<Downloads />
          {:else if app.route.name === "accounts"}<Accounts />
          {:else if app.route.name === "settings"}<Settings />
          {/if}
        </div>
      {/key}
    {/if}
  </main>
</div>

{#if app.newInstanceOpen}<NewInstanceDialog />{/if}
{#if app.tourOpen}<Tour />{/if}
{#if app.updateOpen && app.update}<UpdateDialog />{/if}
{#if app.quitOpen}<QuitDialog />{/if}
<Toasts />

<style>
  .shell {
    position: relative;
    z-index: 1;
    display: grid;
    grid-template-columns: 220px 1fr;
    height: 100vh;
  }
  aside {
    display: flex;
    flex-direction: column;
    padding: 18px 12px 12px;
    background: var(--surface-0);
    border-right: 1px solid var(--border);
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 10px;
    font-weight: 750;
    font-size: 16px;
    padding: 0 10px 18px;
    letter-spacing: -0.01em;
  }
  .logo {
    width: 30px;
    height: 30px;
    margin: -4px -2px -4px -4px;
    filter: drop-shadow(0 0 10px var(--accent-glow));
  }
  .brand .sub {
    color: var(--text-faint);
    font-weight: 500;
  }
  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }
  nav button {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 9px 12px;
    border: 0;
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--text-dim);
    text-align: left;
    font-weight: 550;
    transition: background 0.12s, color 0.12s;
  }
  nav button:hover {
    background: var(--surface-1);
    color: var(--text);
  }
  nav button.active {
    background: var(--surface-2);
    color: var(--text);
  }
  nav button.active :global(svg) {
    color: var(--accent);
  }
  nav span:not(.count) {
    flex: 1;
  }
  .count {
    font-size: 11px;
    font-weight: 700;
    min-width: 20px;
    text-align: center;
    padding: 1px 6px;
    border-radius: 999px;
    background: var(--accent);
    color: var(--accent-ink);
  }
  .count.dim {
    background: var(--surface-3);
    color: var(--text-dim);
  }
  .spacer {
    flex: 1;
  }
  .who {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px;
    border: 1px solid var(--border);
    border-radius: var(--radius);
    background: var(--surface-1);
    color: var(--text);
    text-align: left;
  }
  .update {
    display: flex;
    align-items: center;
    gap: 10px;
    margin-bottom: 8px;
    padding: 9px 12px;
    border: 1px solid color-mix(in srgb, var(--accent) 40%, transparent);
    border-radius: var(--radius);
    background: var(--accent-soft);
    color: var(--accent);
    text-align: left;
  }
  .avatar {
    width: 32px;
    height: 32px;
    border-radius: var(--radius-sm);
    display: grid;
    place-items: center;
    font-weight: 700;
    background: linear-gradient(145deg, #57453b, #241b17);
  }
  .who-text {
    display: flex;
    flex-direction: column;
    min-width: 0;
    font-size: 13px;
  }
  .who-text b {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .who-text span {
    font-size: 11px;
    color: var(--text-dim);
  }
  /* With a background, the sidebar and cards let it show through a little. */
  .has-bg aside {
    background: rgba(16, 13, 12, 0.78);
  }
  .has-bg :global(.card) {
    background: rgba(23, 19, 17, 0.86);
  }
  main {
    overflow-y: auto;
    overflow-x: hidden;
  }
  .route {
    animation: enter 0.18s ease-out;
  }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(4px);
    }
  }
  .pad {
    padding: 16px;
  }
</style>
