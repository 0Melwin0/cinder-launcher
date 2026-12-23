<script module lang="ts">
  // Pictures read out of files, by their hash.
  const cache = new Map<string, Promise<string | null>>();
</script>

<script lang="ts">
  // A mod's picture: the site's, or else the one inside its own file.
  import Icon from "./Icon.svelte";
  import { api, type InstalledItem } from "../lib/api";

  let { id, item, size = 36 }: { id: string; item: InstalledItem; size?: number } = $props();

  let inside = $state<string | null>(null);
  let failed = $state(false);
  const src = $derived(item.icon_url && !failed ? item.icon_url : inside);

  $effect(() => {
    void item.icon_url;
    failed = false;
  });
  $effect(() => {
    if (item.icon_url && !failed) return;
    let current = true;
    let p = cache.get(item.sha1);
    if (!p) {
      p = api.contentIcon(id, item.kind, item.filename).catch(() => null);
      cache.set(item.sha1, p);
    }
    p.then((i) => current && (inside = i));
    return () => (current = false);
  });
</script>

{#if src}
  <img {src} alt="" loading="lazy" style="width:{size}px;height:{size}px" onerror={() => (failed = true)} />
{:else}
  <div class="noicon" style="width:{size}px;height:{size}px"><Icon name="cube" size={size / 2} /></div>
{/if}

<style>
  img,
  .noicon {
    border-radius: var(--radius-sm);
    flex-shrink: 0;
    background: var(--surface-2);
    object-fit: cover;
  }
  .noicon {
    display: grid;
    place-items: center;
    color: var(--text-faint);
  }
</style>
