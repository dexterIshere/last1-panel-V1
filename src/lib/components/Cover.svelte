<!-- Game cover, 2:3. Steam's own if this PC has it, otherwise one of ours (docs/DA.md):
     black, bands in the corner, the name. -->
<script lang="ts" module>
  import { fit, guess } from "$lib/util/title";

  const FONT = "900 100px Archivo";
  let pen: CanvasRenderingContext2D | null = null;
  /** The titles' font is there: names can be measured. */
  let loaded = $state(false);

  function measure(piece: string): number {
    pen ??= document.createElement("canvas").getContext("2d");
    if (!pen) return guess(piece);
    pen.font = `${FONT}, system-ui, sans-serif`;
    return pen.measureText(piece).width / 100;
  }

  if (typeof document !== "undefined") document.fonts.load(FONT).then(() => (loaded = true), () => undefined);
</script>

<script lang="ts">
  import { coverKey, onscreen, pictures } from "$lib/state/pictures.svelte";

  let { appId = null, name }: { appId?: number | null; name: string } = $props();

  const picture = $derived(appId === null ? null : pictures.get(coverKey(appId)));
</script>

<div class="cover" class:cover--ours={!picture} aria-hidden="true" use:onscreen={() => appId !== null && pictures.askCover(appId)}>
  {#if picture}
    <img src={picture} alt="" draggable="false" />
  {:else}
    <span class="cover__bands cover__bands--top"></span>
    <span class="cover__bands"></span>
    <span class="cover__name" style:font-size="{fit(name, loaded ? measure : guess)}cqw">{name}</span>
  {/if}
</div>

<style>
  .cover {
    position: relative;
    container-type: inline-size;
    aspect-ratio: 2 / 3;
    overflow: hidden;
    background: var(--color-surface-raised);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    animation: appear var(--duration-fast) var(--ease-out);
  }

  .cover--ours {
    display: grid;
    place-items: center;
    color: var(--color-heading);
  }

  .cover__name {
    display: -webkit-box;
    overflow: hidden;
    width: 100%;
    padding: 0 8cqw;
    font-family: var(--font-display);
    font-weight: var(--weight-display);
    line-height: 1;
    letter-spacing: var(--tracking-tight);
    line-break: strict;
    text-transform: uppercase;
    -webkit-box-orient: vertical;
    line-clamp: 5;
    -webkit-line-clamp: 5;
  }

  .cover__bands {
    position: absolute;
    right: 0;
    bottom: 0;
    width: 46cqw;
    height: 46cqw;
    background: var(--color-border-strong);
    mask: var(--shape-bands-corner) 100% 100% / 100% 100% no-repeat;
  }

  .cover__bands--top {
    top: 0;
    right: auto;
    bottom: auto;
    left: 0;
    width: 29cqw;
    height: 29cqw;
    mask-image: var(--shape-bands-corner-tl);
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
