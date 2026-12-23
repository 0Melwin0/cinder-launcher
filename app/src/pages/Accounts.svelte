<script lang="ts">
  import { listen } from "@tauri-apps/api/event";
  import Modal from "../components/Modal.svelte";
  import Icon from "../components/Icon.svelte";
  import SkinDialog from "../components/SkinDialog.svelte";
  import { api, errorText, type DeviceCode } from "../lib/api";
  import { app, go, refreshAccounts, toast } from "../lib/store.svelte";
  import { relativeTime } from "../lib/format";

  let login = $state<DeviceCode | null>(null);
  let starting = $state(false);
  let loginError = $state<string | null>(null);
  let copied = $state(false);
  let skinFor = $state<{ id: string; name: string } | null>(null);

  $effect(() => {
    refreshAccounts();
    let un: (() => void) | undefined;
    listen<{ result: "success"; name: string } | { result: "error"; message: string }>("account-login", (e) => {
      if (e.payload.result === "success") {
        toast(`Signed in as ${e.payload.name}`, "success");
        login = null;
        refreshAccounts();
      } else {
        loginError = e.payload.message;
      }
    }).then((u) => (un = u));
    return () => un?.();
  });

  async function start() {
    starting = true;
    loginError = null;
    try {
      login = await api.loginStart();
    } catch (e) {
      loginError = errorText(e);
    } finally {
      starting = false;
    }
  }

  async function copy() {
    if (!login) return;
    await navigator.clipboard.writeText(login.user_code);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  async function remove(id: string, name: string) {
    await api.removeAccount(id);
    toast(`Signed out ${name}; its stored tokens were deleted`, "info");
  }
</script>

<div class="page narrow">
  <div class="head">
    <h1>Accounts</h1>
    <button class="primary" onclick={start} disabled={starting}><Icon name="plus" size={16} /> {starting ? "Contacting Microsoft…" : "Add Microsoft account"}</button>
  </div>

  {#if loginError && !login}
    <div class="banner error"><Icon name="alert" size={16} /> <span>{loginError}</span>
      {#if loginError.includes("Settings")}<button class="link" onclick={() => go({ name: "settings" })}>Open Settings</button>{/if}
    </div>
  {/if}

  {#if app.accounts.accounts.length === 0}
    <div class="card empty">
      <Icon name="user" size={36} />
      <p>Sign in with the Microsoft account that owns Minecraft: Java Edition.</p>
      <p class="muted small">Tokens are stored in the Windows Credential Manager, never in plain files.</p>
    </div>
  {:else}
    <div class="list">
      {#each app.accounts.accounts as a (a.id)}
        <div class={["acc", "card", { default: a.id === app.accounts.default_id }]}>
          <div class="face">{a.name[0]?.toUpperCase() ?? "?"}</div>
          <div class="body">
            <b>{a.name}</b>
            <span class="muted small">{a.id} · added {relativeTime(a.added_at)}{a.owns_game_entitlement ? "" : " · Game Pass / no store entitlement"}</span>
          </div>
          <button class="ghost sm" onclick={() => (skinFor = { id: a.id, name: a.name })}><Icon name="user" size={14} /> Skin & cape</button>
          {#if a.id === app.accounts.default_id}<span class="pill">Default</span>{:else}<button class="ghost sm" onclick={() => api.setDefaultAccount(a.id)}>Make default</button>{/if}
          <button class="ghost icon" onclick={() => remove(a.id, a.name)} aria-label="Sign out"><Icon name="trash" size={16} /></button>
        </div>
      {/each}
    </div>
  {/if}

  <section class="card pad offline">
    <h3>Offline play</h3>
    {#if app.accounts.offline_allowed}
      <p class="muted small">
        {app.info?.dev_offline && !app.accounts.accounts.length ? "Development build: offline play is enabled without an account." : "Available because an account that owns Minecraft is signed in."}
        Offline name: <b>{app.settings?.offline_name}</b> (change it in Settings).
      </p>
    {:else}
      <p class="muted small">Becomes available after you add a Microsoft account that owns Minecraft.</p>
    {/if}
  </section>
</div>

{#if login}
  <Modal title="Sign in with Microsoft" onclose={() => (login = null)} width={460}>
    <ol class="steps">
      <li>Open <button class="link" onclick={() => api.openUrl(login!.verification_uri)}>{login.verification_uri} <Icon name="external" size={13} /></button></li>
      <li>Enter this code:</li>
    </ol>
    <button class="code" onclick={copy} title="Copy">{login.user_code}<span class="muted small">{copied ? "Copied" : "Click to copy"}</span></button>
    {#if loginError}
      <div class="banner error"><Icon name="alert" size={16} /> {loginError}</div>
    {:else}
      <div class="waiting muted"><Icon name="spinner" size={16} /> Waiting for you to finish in the browser…</div>
    {/if}
  </Modal>
{/if}

{#if skinFor}
  <SkinDialog id={skinFor.id} name={skinFor.name} onclose={() => (skinFor = null)} />
{/if}

<style>
  .narrow {
    max-width: 760px;
  }
  .head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 16px;
  }
  h1 {
    font-size: 22px;
    margin: 0;
  }
  .list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .acc {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 14px;
  }
  .acc.default {
    border-color: color-mix(in srgb, var(--accent) 35%, transparent);
  }
  .face {
    width: 40px;
    height: 40px;
    border-radius: var(--radius-sm);
    display: grid;
    place-items: center;
    font-weight: 700;
    font-size: 18px;
    background: linear-gradient(145deg, #475569, #1e293b);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .pill {
    font-size: 12px;
    padding: 3px 10px;
    border-radius: 999px;
    background: var(--accent-soft);
    color: var(--accent);
  }
  .small {
    font-size: 12px;
  }
  .empty {
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 40px;
    text-align: center;
    color: var(--text-dim);
  }
  .empty p {
    margin: 6px 0 0;
  }
  .offline {
    margin-top: 16px;
  }
  .offline h3 {
    margin: 0 0 6px;
    font-size: 14px;
  }
  .offline p {
    margin: 0;
  }
  .pad {
    padding: 16px 18px;
  }
  .banner {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px;
    border-radius: var(--radius-sm);
    background: rgba(239, 68, 68, 0.1);
    border: 1px solid rgba(239, 68, 68, 0.35);
    font-size: 13px;
    margin-bottom: 14px;
  }
  .steps {
    margin: 0 0 12px;
    padding-left: 20px;
    line-height: 1.9;
  }
  .code {
    width: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    padding: 16px;
    font-size: 30px;
    font-family: var(--mono);
    letter-spacing: 0.15em;
    font-weight: 700;
    border-radius: var(--radius);
    background: var(--surface-0);
    border: 1px dashed var(--border-strong);
    color: var(--text);
  }
  .waiting {
    display: flex;
    gap: 8px;
    align-items: center;
    margin-top: 14px;
    font-size: 13px;
  }
</style>
