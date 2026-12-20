<script lang="ts">
  import { convertFileSrc } from "@tauri-apps/api/core";
  import { api } from "../lib/api";
  import { app } from "../lib/store.svelte";

  let src = $state<string | null>(null);
  let video = $state<HTMLVideoElement | null>(null);
  const name = $derived(app.settings?.background ?? "");
  const opacity = $derived(app.settings?.background_opacity ?? 0);
  const blur = $derived(app.settings?.background_blur ?? 0);
  const isVideo = $derived(/\.(mp4|webm)$/i.test(name));

  // Ask the backend for the file whenever the chosen background changes.
  $effect(() => {
    if (!name) {
      src = null;
      return;
    }
    api.backgroundSrc().then((p) => (src = p ? convertFileSrc(p) : null));
  });

  // Don't decode video frames while the window is minimised or hidden.
  $effect(() => {
    const v = video;
    if (!v) return;
    const sync = () => (document.hidden || opacity === 0 ? v.pause() : v.play().catch(() => {}));
    sync();
    document.addEventListener("visibilitychange", sync);
    return () => document.removeEventListener("visibilitychange", sync);
  });
</script>

{#if src}
  <div class="bg" style:opacity style:filter={blur ? `blur(${blur}px)` : null} style:inset={blur ? `-${blur * 2}px` : "0"}>
    {#if isVideo}
      <video bind:this={video} {src} autoplay muted loop playsinline disablepictureinpicture></video>
    {:else}
      <img {src} alt="" />
    {/if}
  </div>
{/if}

<style>
  .bg {
    position: fixed;
    z-index: 0;
    pointer-events: none;
    transition: opacity 0.2s;
  }
  video,
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
