<!-- What the settings do to a game: its picture, run through the vibrance and the curves. -->
<script lang="ts" module>
  /** Enough for the widest preview, light enough to follow a slider. */
  const WIDTH = 720;
  const sources = new Map<string, Promise<ImageData>>();

  function pixels(url: string): Promise<ImageData> {
    let source = sources.get(url);
    if (!source) {
      source = read(url);
      sources.set(url, source);
    }
    return source;
  }

  async function read(url: string): Promise<ImageData> {
    const image = new Image();
    image.src = url;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = Math.min(WIDTH, image.naturalWidth);
    canvas.height = Math.max(1, Math.round((image.naturalHeight * canvas.width) / image.naturalWidth));
    const pen = canvas.getContext("2d", { willReadFrequently: true })!;
    pen.drawImage(image, 0, 0, canvas.width, canvas.height);
    return pen.getImageData(0, 0, canvas.width, canvas.height);
  }
</script>

<script lang="ts">
  import type { ColorAdjust } from "$lib/api/types";
  import photo from "$lib/assets/scene.jpg?inline";
  import { grade } from "$lib/grade";

  let { adjust, vibrance = 50, picture }: { adjust: ColorAdjust; vibrance?: number; picture: string | undefined } = $props();

  let canvas = $state<HTMLCanvasElement | null>(null);
  let source = $state.raw<ImageData | null>(null);

  $effect(() => {
    if (!picture) return;
    let stale = false;
    pixels(picture)
      .catch(() => pixels(photo)) // damaged in Steam's cache
      .then((read) => {
        if (!stale) source = read;
      }, () => undefined);
    return () => (stale = true);
  });

  $effect(() => {
    const pen = canvas?.getContext("2d");
    if (!canvas || !pen || !source) return;
    if (canvas.width !== source.width || canvas.height !== source.height) {
      canvas.width = source.width;
      canvas.height = source.height;
    }
    const result = pen.createImageData(source.width, source.height);
    grade(source.data, result.data, adjust, vibrance);
    pen.putImageData(result, 0, 0);
  });
</script>

<canvas bind:this={canvas} width="2" height="1" aria-hidden="true"></canvas>

<style>
  canvas {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    background: var(--color-surface-raised);
  }
</style>
