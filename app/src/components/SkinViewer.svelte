<script lang="ts">
  // The skin on a 3D character: drag (or use the arrow keys) to turn it.
  import { onMount } from "svelte";
  import SkinPreview from "./SkinPreview.svelte";
  import { app } from "../lib/store.svelte";
  import { SkinScene } from "../lib/skin3d";

  /** Pictures as data URLs. */
  let { skin, slim = false, cape = null, back = false }: { skin: string | null; slim?: boolean; cape?: string | null; back?: boolean } = $props();

  let canvas = $state<HTMLCanvasElement>();
  let flat = $state(false);
  let scene: SkinScene | null = null;
  let yaw = 0.45;
  let pitch = 0.12;
  let turned = false;
  let drag: { x: number; y: number } | null = null;
  let frame = 0;
  let last = 0;
  let time = 0;
  const still = $derived(!!app.settings?.reduce_motion);

  function render(now: number) {
    frame = 0;
    const dt = Math.min(0.05, (now - last) / 1000 || 0);
    last = now;
    if (!still) {
      time += dt;
      if (!turned) yaw += dt * 0.5;
    }
    scene?.draw(yaw, pitch, still ? 0.12 : Math.sin(time * 2.2) * 0.3);
    if (!still) request();
  }
  function request() {
    if (!frame && scene) frame = requestAnimationFrame(render);
  }
  function load(src: string | null) {
    return new Promise<HTMLImageElement | null>((ok) => {
      if (!src) return ok(null);
      const img = new Image();
      img.onload = () => ok(img);
      img.onerror = () => ok(null);
      img.src = src;
    });
  }

  onMount(() => {
    try {
      scene = new SkinScene(canvas!);
    } catch (e) {
      console.warn("3D preview unavailable", e);
      flat = true;
      return;
    }
    const resize = new ResizeObserver(request);
    resize.observe(canvas!);
    return () => {
      resize.disconnect();
      cancelAnimationFrame(frame);
      scene?.dispose();
      scene = null;
    };
  });
  $effect(() => {
    const look = [load(skin), load(cape)] as const;
    const s = slim;
    let current = true;
    Promise.all(look).then(([a, b]) => {
      if (!current || !scene) return;
      scene.set({ skin: a, slim: s, cape: b });
      request();
    });
    return () => (current = false);
  });
  // Choosing a cape turns the character round to show it.
  $effect(() => {
    yaw = back ? Math.PI + 0.45 : 0.45;
    turned = back;
    request();
  });
  $effect(() => {
    void still;
    request();
  });

  function move(e: PointerEvent) {
    if (!drag) return;
    yaw += (e.clientX - drag.x) * 0.012;
    pitch = Math.max(-1, Math.min(1, pitch + (e.clientY - drag.y) * 0.008));
    drag = { x: e.clientX, y: e.clientY };
    request();
  }
  function key(e: KeyboardEvent) {
    const d = { ArrowLeft: [-0.25, 0], ArrowRight: [0.25, 0], ArrowUp: [0, -0.15], ArrowDown: [0, 0.15] }[e.key];
    if (!d) return;
    e.preventDefault();
    turned = true;
    yaw += d[0];
    pitch = Math.max(-1, Math.min(1, pitch + d[1]));
    request();
  }
</script>

{#if flat}
  <div class="flat">{#if skin}<SkinPreview url={skin} {slim} scale={9} />{/if}</div>
{:else}
  <canvas
    bind:this={canvas}
    tabindex="0"
    aria-label="3D preview of the skin. Drag or use the arrow keys to turn it."
    onpointerdown={(e) => {
      drag = { x: e.clientX, y: e.clientY };
      turned = true;
      canvas!.setPointerCapture(e.pointerId);
    }}
    onpointermove={move}
    onpointerup={() => (drag = null)}
    onpointercancel={() => (drag = null)}
    onkeydown={key}
  ></canvas>
{/if}

<style>
  canvas,
  .flat {
    display: block;
    width: 100%;
    height: 100%;
  }
  canvas {
    cursor: grab;
    touch-action: none;
    border-radius: var(--radius);
  }
  canvas:active {
    cursor: grabbing;
  }
  .flat {
    display: grid;
    place-items: center;
  }
</style>
