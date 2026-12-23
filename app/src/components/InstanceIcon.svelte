<script lang="ts" module>
  import { api } from "../lib/api";
  import Icon from "./Icon.svelte";

  /** Glyphs an instance can use as its icon (names from Icon.svelte). */
  export const glyphs = ["sword", "pickaxe", "cube", "tree", "leaf", "flame", "gem", "heart", "skull", "shield", "flask", "book", "globe", "mountain", "castle", "crown", "bolt", "moon", "fish", "gamepad", "rocket", "star"];

  /** Icon value parts: `color:<palette>` (initials), `glyph:<name>:<palette>`, `custom:<file>`. */
  export function parseIcon(icon: string | null | undefined): { glyph: string | null; palette: string | null } {
    if (icon?.startsWith("glyph:")) {
      const [, g, p] = icon.split(":");
      return { glyph: g ?? null, palette: p ?? null };
    }
    if (icon?.startsWith("color:")) return { glyph: null, palette: icon.slice(6) };
    return { glyph: null, palette: null };
  }

  export const palettes: Record<string, [string, string]> = {
    emerald: ["#34d399", "#065f46"],
    sky: ["#38bdf8", "#1e3a8a"],
    amber: ["#fbbf24", "#92400e"],
    rose: ["#fb7185", "#881337"],
    violet: ["#a78bfa", "#4c1d95"],
    slate: ["#94a3b8", "#1e293b"],
    lime: ["#a3e635", "#365314"],
    orange: ["#fb923c", "#7c2d12"],
    ember: ["#ffb347", "#c2410c"],
    ice: ["#a5f3fc", "#155e75"],
    pink: ["#f9a8d4", "#9d174d"],
    night: ["#64748b", "#0f172a"],
  };
  const keys = Object.keys(palettes);
  // Automatic colours use the first eight only, so adding palettes never recolours existing instances.
  const autoKeys = keys.slice(0, 8);

  // Custom icons are fetched once per (id, icon) pair.
  const cache = new Map<string, Promise<string | null>>();
  let epoch = $state(0);
  /** Show a replaced picture right away, even one of the same type. */
  export function refreshIcons() {
    cache.clear();
    epoch++;
  }
  function customIcon(id: string, icon: string) {
    const key = `${id}|${icon}|${epoch}`;
    if (!cache.has(key)) cache.set(key, api.instanceIcon(id).catch(() => null));
    return cache.get(key)!;
  }

  function hash(s: string) {
    let h = 0;
    for (const c of s) h = (h * 31 + c.charCodeAt(0)) | 0;
    return Math.abs(h);
  }
</script>

<script lang="ts">
  let { id, name, icon = null, size = 56 }: { id: string; name: string; icon?: string | null; size?: number } = $props();

  const parts = $derived(parseIcon(icon));
  const palette = $derived((parts.palette && palettes[parts.palette]) || palettes[autoKeys[hash(name) % autoKeys.length]!]!);
  const letters = $derived(
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((w) => w[0]!.toUpperCase())
      .join("") || "?",
  );
  let src = $state<string | null>(null);
  $effect(() => {
    src = null;
    if (icon?.startsWith("custom:")) {
      const want = icon;
      customIcon(id, icon).then((url) => {
        if (icon === want) src = url;
      });
    }
  });
</script>

<div
  class="tile"
  style="width:{size}px;height:{size}px;font-size:{size * 0.38}px;--a:{palette[0]};--b:{palette[1]}"
>
  {#if src}
    <img {src} alt="" />
  {:else if parts.glyph}
    <Icon name={parts.glyph} size={Math.round(size * 0.55)} />
  {:else}
    {letters}
  {/if}
</div>

<style>
  .tile {
    flex-shrink: 0;
    border-radius: 22%;
    display: grid;
    place-items: center;
    font-weight: 700;
    letter-spacing: -0.02em;
    color: rgba(255, 255, 255, 0.95);
    background: linear-gradient(145deg, var(--a), var(--b));
    box-shadow: inset 0 1px 0 rgba(255, 255, 255, 0.25), 0 4px 14px rgba(0, 0, 0, 0.35);
    overflow: hidden;
    text-shadow: 0 1px 2px rgba(0, 0, 0, 0.35);
    user-select: none;
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    image-rendering: pixelated;
  }
</style>
