<script lang="ts">
  // Installs a mod or pack into an instance or server. Asks first when other
  // files come along or something doesn't fit.
  import { open } from "@tauri-apps/plugin-dialog";
  import Icon from "./Icon.svelte";
  import Modal from "./Modal.svelte";
  import { api, errorText, type ContentKind, type InstallPlan, type Provider } from "../lib/api";
  import { toast } from "../lib/store.svelte";

  interface Target {
    id: string;
    name: string;
  }
  interface Wanted {
    provider: Provider;
    kind: ContentKind;
    project: string;
    title: string;
    /** null = the newest that fits. */
    version: string | null;
  }

  let plan = $state<(Wanted & { plan: InstallPlan; inst: Target }) | null>(null);
  let planBusy = $state(false);

  /** Resolves once it's installed, has failed, or waits for an answer. */
  export async function install(inst: Target, w: Wanted) {
    try {
      const pl = await api.contentPlan(inst.id, w.provider, w.kind, w.project, w.version);
      if (pl.files.length === 0 && pl.conflicts.length === 0) {
        toast(`${w.title} is already installed in ${inst.name}.`);
      } else if (pl.files.length <= 1 && pl.conflicts.length === 0) {
        await run(inst, w);
      } else {
        plan = { ...w, inst, plan: pl };
      }
    } catch (e) {
      toast(errorText(e), "error", 8000);
    }
  }

  async function run(inst: Target, w: Wanted) {
    const files = await api.contentInstall(inst.id, w.provider, w.kind, w.project, w.version);
    if (files.length) toast(`Installed ${w.title}${files.length > 1 ? ` and ${files.length - 1} dependenc${files.length === 2 ? "y" : "ies"}` : ""} into ${inst.name}.`, "success");
  }

  async function confirmPlan() {
    if (!plan) return;
    planBusy = true;
    try {
      await run(plan.inst, plan);
      // Keep the dialog open while manual downloads are still to do.
      if (!plan.plan.conflicts.some((c) => c.type === "manual_download")) plan = null;
      else plan.plan.files = [];
    } catch (e) {
      toast(errorText(e), "error", 8000);
    } finally {
      planBusy = false;
    }
  }

  async function addDownloaded() {
    if (!plan) return;
    const picked = await open({ multiple: true, filters: [{ name: "Mods and packs", extensions: ["jar", "zip"] }] });
    if (!picked) return;
    try {
      const n = await api.contentAddFiles(plan.inst.id, plan.kind, Array.isArray(picked) ? picked : [picked]);
      toast(`Added ${n} file${n === 1 ? "" : "s"}.`, "success");
    } catch (e) {
      toast(errorText(e), "error", 8000);
    }
  }
</script>

{#if plan}
  <Modal title="Install {plan.title}" width={560} onclose={() => (plan = null)}>
    <div class="plan">
      {#if plan.plan.files.length}
        <p class="muted">These files go into <b>{plan.inst.name}</b>:</p>
        <ul>
          {#each plan.plan.files as f}
            <li>
              <b>{f.title}</b> {f.version.version_number}
              {#if f.required_by}<span class="muted"> · needed by {f.required_by}</span>{/if}
              {#if f.replaces}<span class="muted"> · replaces {f.replaces}</span>{/if}
            </li>
          {/each}
        </ul>
      {/if}
      {#if plan.plan.already_installed.length}
        <p class="muted small">Already installed: {plan.plan.already_installed.join(", ")}</p>
      {/if}
      {#each plan.plan.conflicts as c}
        <div class="conflict">
          <Icon name="alert" size={16} />
          {#if c.type === "missing"}
            <span>No version of <b>{c.title}</b> fits this instance{c.required_by ? ` (needed by ${c.required_by})` : ""}. It may not work without it.</span>
          {:else if c.type === "incompatible"}
            <span><b>{c.title}</b> is marked incompatible with <b>{c.with}</b>.</span>
          {:else}
            <div>
              <span>
                <b>{c.title}</b>: the author only allows downloads from the CurseForge website. Download <span class="mono">{c.filename}</span> there, then
                add it here.
              </span>
              <div class="row">
                <button onclick={() => api.openUrl(c.page_url)}><Icon name="external" size={14} /> Open download page</button>
                <button onclick={addDownloaded}><Icon name="plus" size={14} /> Add downloaded file…</button>
              </div>
            </div>
          {/if}
        </div>
      {/each}
      <div class="row end">
        <button onclick={() => (plan = null)}>{plan.plan.files.length ? "Cancel" : "Done"}</button>
        {#if plan.plan.files.length}
          <button class="primary" disabled={planBusy} onclick={confirmPlan}>
            {#if planBusy}<Icon name="spinner" size={14} />{/if} Install {plan.plan.files.length} file{plan.plan.files.length === 1 ? "" : "s"}
          </button>
        {/if}
      </div>
    </div>
  </Modal>
{/if}

<style>
  .row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 8px;
  }
  .row.end {
    justify-content: flex-end;
    margin-top: 16px;
  }
  .plan ul {
    margin: 6px 0 10px;
    padding-left: 20px;
    line-height: 1.7;
  }
  .conflict {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    padding: 10px 12px;
    margin-top: 8px;
    border-radius: var(--radius-sm);
    background: rgba(250, 204, 21, 0.08);
    color: #fde68a;
  }
  .conflict span {
    color: var(--text);
  }
  .small {
    font-size: 12px;
  }
  .mono {
    font-family: var(--mono);
  }
</style>
