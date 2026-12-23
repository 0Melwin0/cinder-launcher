<script lang="ts">
  // Front view of a Minecraft skin, cut from the picture (a data URL) with CSS.
  import { hatIsEmpty } from "../lib/skin3d";

  let { url, slim = false, scale = 6 }: { url: string; slim?: boolean; scale?: number } = $props();

  // Old 64×32 skins have no separate left limbs: those mirror the right ones.
  let legacy = $state(false);
  let hat = $state(true);
  $effect(() => {
    const img = new Image();
    img.onload = () => {
      legacy = img.naturalHeight === 32;
      hat = !hatIsEmpty(img);
    };
    img.src = url;
  });

  type Part = { x: number; y: number; w: number; h: number; at: [number, number]; flip?: boolean; overlay?: boolean };
  const parts = $derived.by((): Part[] => {
    const arm = slim ? 3 : 4;
    const list: Part[] = [
      { x: 8, y: 8, w: 8, h: 8, at: [4, 0] }, // head
      { x: 20, y: 20, w: 8, h: 12, at: [4, 8] }, // body
      { x: 44, y: 20, w: arm, h: 12, at: [4 - arm, 8] }, // right arm
      { x: 4, y: 20, w: 4, h: 12, at: [4, 20] }, // right leg
      legacy ? { x: 44, y: 20, w: arm, h: 12, at: [12, 8], flip: true } : { x: 36, y: 52, w: arm, h: 12, at: [12, 8] }, // left arm
      legacy ? { x: 4, y: 20, w: 4, h: 12, at: [8, 20], flip: true } : { x: 20, y: 52, w: 4, h: 12, at: [8, 20] }, // left leg
    ];
    if (hat) list.push({ x: 40, y: 8, w: 8, h: 8, at: [4, 0], overlay: true });
    if (!legacy) {
      list.push(
        { x: 20, y: 36, w: 8, h: 12, at: [4, 8], overlay: true }, // jacket
        { x: 44, y: 36, w: arm, h: 12, at: [4 - arm, 8], overlay: true },
        { x: 52, y: 52, w: arm, h: 12, at: [12, 8], overlay: true },
        { x: 4, y: 36, w: 4, h: 12, at: [4, 20], overlay: true },
        { x: 4, y: 52, w: 4, h: 12, at: [8, 20], overlay: true },
      );
    }
    return list;
  });
</script>

<div class="skin" style="width:{16 * scale}px;height:{32 * scale}px" role="img" aria-label="Skin preview">
  {#each parts as p}
    <div
      class={["part", { flip: p.flip }]}
      style="left:{p.at[0] * scale}px;top:{p.at[1] * scale}px;width:{p.w * scale}px;height:{p.h * scale}px;background-image:url('{url}');background-size:{64 * scale}px {(legacy ? 32 : 64) * scale}px;background-position:-{p.x * scale}px -{p.y * scale}px"
    ></div>
  {/each}
</div>

<style>
  .skin {
    position: relative;
    flex: none;
  }
  .part {
    position: absolute;
    image-rendering: pixelated;
    background-repeat: no-repeat;
  }
  .flip {
    transform: scaleX(-1);
  }
</style>
