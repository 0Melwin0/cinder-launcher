<script lang="ts">
  // First-run tour: spotlights each sidebar entry with its page open behind it.
  import { untrack } from "svelte";
  import Icon from "./Icon.svelte";
  import { app, go, type Route } from "../lib/store.svelte";

  type Step = { route: "home" | "library" | "servers" | "discover" | "skins" | "downloads" | "accounts" | "settings"; title: string; text: string; spot: boolean };
  const steps: Step[] = [
    { route: "home", spot: false, title: "Welcome to Cinder", text: "Here's a quick look at where everything is. It takes about 20 seconds." },
    { route: "accounts", spot: true, title: "Sign in here", text: "Add your Microsoft account to play online." },
    {
      route: "library",
      spot: true,
      title: "Your instances",
      text: "Each instance is its own Minecraft, with its own version, mods and worlds. Make one with New, or bring in a modpack file with Import. Open an instance to find its worlds, screenshots, servers and settings.",
    },
    { route: "servers", spot: true, title: "Host a server", text: "Run a Minecraft server on this computer, from scratch or with the mods of one of your instances." },
    { route: "discover", spot: true, title: "Find mods and modpacks", text: "Browse mods, resource packs, shaders and modpacks. Pick an instance at the top and you'll only see what fits it." },
    { route: "skins", spot: true, title: "Skins and capes", text: "Try skins and capes on in 3D before you wear them. Skins you wear are saved, so you can go back to an old one." },
    { route: "downloads", spot: true, title: "Watch downloads", text: "Everything being installed shows up here, with its progress and speed." },
    { route: "settings", spot: true, title: "Make it yours", text: "Colours, backgrounds, memory, Java and more. To see this tour again, look under About." },
  ];

  let i = $state(0);
  let hole = $state<{ x: number; y: number; w: number; h: number } | null>(null);
  let next = $state<HTMLButtonElement | null>(null);
  const step = $derived(steps[i]);
  const last = $derived(i === steps.length - 1);

  function measure() {
    const el = step.spot ? document.querySelector(`[data-tour="${step.route}"]`) : null;
    if (!el) {
      hole = null;
      return;
    }
    const r = el.getBoundingClientRect();
    hole = { x: r.left - 4, y: r.top - 4, w: r.width + 8, h: r.height + 8 };
  }
  $effect(() => {
    const route = step.route;
    untrack(() => {
      go({ name: route } as Route);
      measure();
      next?.focus();
    });
  });

  function close(create = false) {
    app.tourOpen = false;
    go({ name: "home" });
    if (create) app.newInstanceOpen = true;
  }
  function onkeydown(e: KeyboardEvent) {
    if (e.key === "Escape") close();
    else if (e.key === "ArrowRight" && !last) i++;
    else if (e.key === "ArrowLeft" && i > 0) i--;
  }
</script>

<svelte:window {onkeydown} onresize={measure} />

<div class={["tour", { dim: !hole }]}>
  {#if hole}<div class="hole" style="left:{hole.x}px;top:{hole.y}px;width:{hole.w}px;height:{hole.h}px"></div>{/if}
  <div
    class={["tip", { center: !hole }]}
    style={hole ? `left:${hole.x + hole.w + 16}px;top:${Math.max(hole.y, 124)}px` : ""}
    role="dialog"
    aria-modal="true"
    aria-labelledby="tour-title"
    aria-describedby="tour-text"
  >
    {#if !hole}<img src="/logo-mark.svg" alt="" width="52" height="52" />{/if}
    <h2 id="tour-title">{step.title}</h2>
    <p id="tour-text" aria-live="polite">{step.text}</p>
    <div class="foot">
      <div class="dots" role="img" aria-label="Step {i + 1} of {steps.length}">
        {#each steps as _, n}<span class={[{ on: n === i }]}></span>{/each}
      </div>
      {#if !last}<button class="ghost sm" onclick={() => close()}>Skip</button>{/if}
      {#if i > 0}<button class="sm" onclick={() => i--}>Back</button>{/if}
      {#if last && !app.recent.length}<button class="sm" onclick={() => close()}>Done</button>{/if}
      <button class="primary sm" bind:this={next} onclick={() => (last ? close(!app.recent.length) : i++)}>
        {#if !last}{i === 0 ? "Show me around" : "Next"}{:else if app.recent.length}Done{:else}<Icon name="plus" size={14} /> New instance{/if}
      </button>
    </div>
  </div>
</div>

<style>
  .tour {
    position: fixed;
    inset: 0;
    z-index: 55;
    overflow: hidden;
  }
  .tour.dim {
    background: rgba(5, 7, 10, 0.66);
  }
  /* The huge shadow dims everything except the highlighted entry. */
  .hole {
    position: absolute;
    border-radius: var(--radius-sm);
    box-shadow:
      0 0 0 2px var(--accent),
      0 0 0 9999px rgba(5, 7, 10, 0.66);
    transition: all 0.22s ease;
  }
  .tip {
    position: absolute;
    width: 350px;
    padding: 16px 18px;
    background: var(--surface-1);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius);
    box-shadow: 0 24px 80px rgba(0, 0, 0, 0.5);
    transition:
      top 0.22s ease,
      left 0.22s ease;
  }
  .tip.center {
    left: 50%;
    top: 50%;
    width: 400px;
    transform: translate(-50%, -50%);
    text-align: center;
    transition: none;
  }
  h2 {
    margin: 0 0 6px;
    font-size: 16px;
  }
  .center h2 {
    margin-top: 10px;
    font-size: 20px;
  }
  p {
    margin: 0 0 14px;
    color: var(--text-dim);
    line-height: 1.5;
  }
  .foot {
    display: flex;
    align-items: center;
    gap: 6px;
  }
  .foot button {
    white-space: nowrap;
  }
  .dots {
    display: flex;
    gap: 5px;
    margin-right: auto;
  }
  .dots span {
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--border-strong);
  }
  .dots .on {
    background: var(--accent);
  }
</style>
