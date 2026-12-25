<!-- What the settings do to a game: a flat evening scene run through the curves and the
     vibrance. Someone hides in the barn: they show up once the dark tones open. -->
<script lang="ts">
  import type { ColorAdjust } from "$lib/api/types";
  import { applyChannel } from "$lib/color";

  let { adjust, vibrance = 50 }: { adjust: ColorAdjust; vibrance?: number } = $props();

  const byte = (value: number) => Math.round(Math.min(1, Math.max(0, value)) * 255);

  /** Color after vibrance (saturation around luminance), then the curves. */
  function color(r: number, g: number, b: number): string {
    const amount = vibrance / 50;
    const luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    const [vr, vg, vb] = [r, g, b].map((c) => luma + (c - luma) * amount);
    return `rgb(${byte(applyChannel(adjust.red, vr))} ${byte(applyChannel(adjust.green, vg))} ${byte(applyChannel(adjust.blue, vb))})`;
  }

  // every slope at 45°, like the bands (docs/DA.md); back to front
  const SCENE: [d: string, r: number, g: number, b: number][] = [
    ["M0 0h432v240h-432z", 0.36, 0.42, 0.66],
    ["M0 60h432v180h-432z", 0.55, 0.48, 0.62],
    ["M0 100h432v140h-432z", 0.82, 0.55, 0.5],
    // sun
    ["M92 36h44l12 12v44l-12 12h-44l-12-12v-44z", 0.98, 0.76, 0.42],
    // far mountains, then the near ones
    ["M0 128l28-28 24 24 56-56 72 72 32-32 40 40 60-60 40 40 32-32 48 48v96h-432z", 0.33, 0.3, 0.47],
    ["M0 164l36-36 44 44 28-28 36 36h100l48-48 44 44 32-32 64 64v32h-432z", 0.17, 0.25, 0.27],
    // grass and path
    ["M0 180h432v60h-432z", 0.2, 0.36, 0.2],
    ["M168 180h40l60 60h-160z", 0.52, 0.42, 0.31],
    // barn: roof, wall, lit window, dark door
    ["M256 112l44-44h72l44 44z", 0.3, 0.13, 0.12],
    ["M268 112h136v92h-136z", 0.5, 0.21, 0.17],
    ["M364 132h24v24h-24z", 0.99, 0.84, 0.45],
    ["M284 128h60v76h-60z", 0.028, 0.026, 0.035],
    // the one who hides
    ["M306 146h16v14h-16zM300 162h28v22h-6v20h-16v-20h-6zM328 166h20v5h-20z", 0.075, 0.07, 0.085],
    // fir trees
    ["M44 210h12v14h-12zM50 118l28 28h-14l20 20h-14l22 22h-16l16 16v6h-84v-6l16-16h-16l22-22h-14l20-20h-14z", 0.07, 0.17, 0.12],
    // supply crate
    ["M196 206h28v28h-28z", 0.24, 0.62, 0.62],
    ["M196 216h28v8h-28z", 0.93, 0.93, 0.9],
  ];
</script>

<svg viewBox="0 0 432 240" preserveAspectRatio="xMidYMid slice" aria-hidden="true">
  {#each SCENE as [d, r, g, b], i (i)}<path {d} fill={color(r, g, b)} />{/each}
</svg>

<style>
  svg {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
