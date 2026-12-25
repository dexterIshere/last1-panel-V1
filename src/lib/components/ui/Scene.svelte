<!-- Drawing of a page's state, same objects and cuts as the go-to-linux app and
     windows (docs/DA.md over there): a screen, pixel icons, bands in Volt or in the
     teal of Last1 Panel. Decorative: the title next to it says it. -->
<script lang="ts" module>
  import { BANDS, SPARK, cut } from "$lib/shapes";

  export type SceneName = "ready" | "todo" | "clips" | "card";

  // pixel icons, 9 × 9 cells
  const CHECK = "M7 2h2v1h-2zM6 3h2v1h-2zM0 4h2v1h-2zM5 4h2v1h-2zM1 5h2v1h-2zM4 5h2v1h-2zM2 6h3v1h-3zM3 7h1v1h-1z";
  const PAD = "M1 2h7v1h-7zM0 3h2v1h-2zM3 3h4v1h-4zM8 3h1v1h-1zM0 4h1v1h-1zM4 4h5v1h-5zM0 5h2v1h-2zM3 5h3v1h-3zM7 5h2v1h-2zM0 6h9v1h-9zM0 7h3v1h-3zM6 7h3v1h-3zM1 8h1v1h-1zM7 8h1v1h-1z";
  // the "ventilateur" icon, 24 × 24
  const BLADES = "M8 2H13V10H11.5L6 4.5V4zM19.5 6H20L22 8V13H14V11.5zM2 11H10V12.5L4.5 18H4L2 16zM11 14H12.5L18 19.5V20L16 22H11z";
  const PLAY = "M2 0h2v1h-2zM2 1h4v1h-4zM2 2h5v1h-5zM2 3h6v1h-6zM2 4h7v1h-7zM2 5h6v1h-6zM2 6h5v1h-5zM2 7h4v1h-4zM2 8h2v1h-2z";
</script>

<script lang="ts">
  let { name }: { name: SceneName } = $props();
</script>

{#snippet glyph(d: string, x: number, y: number, cell: number, kind: string)}
  <path class="s-{kind} s-px" {d} transform="translate({x} {y}) scale({cell})" />
{/snippet}

<svg class="scene" viewBox="0 0 288 144" aria-hidden="true" focusable="false">
  <path class={name === "ready" ? "s-volt" : "s-teal"} d={BANDS} transform="translate(184 36) scale({104 / 62})" />
  {#if name !== "card"}
    <path class="s-frame" d="M98 112h16v10h-16z" />
    <path class="s-frame" d="M80 122h52l8 8h-68z" />
    <path class="s-frame" d={cut(20, 8, 172, 104, 14)} />
    <path class="s-screen" d={cut(28, 16, 156, 88, 8)} />
  {/if}
  {#if name === "ready"}
    {@render glyph(PAD, 79, 33, 6, "white")}
    <path class="s-volt" d={cut(168, 0, 40, 40, 8)} />
    {@render glyph(CHECK, 174, 6, 3, "ink")}
    {@render glyph(SPARK, 228, 18, 4, "white")}
    {@render glyph(SPARK, 6, 112, 3, "volt")}
  {:else if name === "todo"}
    <!-- what's in place, and what's left -->
    {@render glyph(CHECK, 44, 30, 2, "volt")}
    <path class="s-line" d="M68 32h72v10h-72z" />
    {@render glyph(CHECK, 44, 52, 2, "volt")}
    <path class="s-line" d="M68 54h52v10h-52z" />
    <path class="s-warn" d={cut(44, 74, 18, 18, 4)} />
    <path class="s-white" d="M68 78h84v10h-84z" />
    {@render glyph(SPARK, 214, 16, 4, "volt")}
    {@render glyph(SPARK, 6, 112, 3, "white")}
  {:else if name === "card"}
    <!-- bracket, board, two fans, connector -->
    <path class="s-line" d="M14 20h10v104h-10z" />
    <path class="s-line" d="M48 108h72v12h-72z" />
    <path class="s-frame" d={cut(24, 28, 192, 80, 14)} />
    {#each [72, 160] as x (x)}
      <path class="s-screen" d={cut(x - 30, 38, 60, 60, 16)} />
      <path class="s-white" d={BLADES} transform="translate({x - 24} 44) scale(2)" />
    {/each}
    {@render glyph(SPARK, 236, 16, 4, "white")}
    {@render glyph(SPARK, 0, 6, 3, "teal")}
  {:else}
    {@render glyph(PLAY, 79, 33, 6, "white")}
    <path class="s-warn" d={cut(160, 24, 12, 12, 3)} />
    {@render glyph(SPARK, 214, 16, 4, "white")}
    {@render glyph(SPARK, 6, 112, 3, "teal")}
  {/if}
</svg>

<style>
  .scene {
    display: block;
    flex: none;
    width: min(22rem, 40%);
  }

  .s-px {
    shape-rendering: crispEdges;
  }

  .s-frame {
    fill: var(--color-border);
  }

  .s-screen {
    fill: var(--color-surface);
  }

  .s-line {
    fill: var(--color-border-strong);
  }

  .s-white {
    fill: var(--color-heading);
  }

  .s-volt {
    fill: var(--color-volt);
  }

  .s-teal {
    fill: var(--color-panel);
  }

  .s-warn {
    fill: var(--color-warning);
  }

  .s-ink {
    fill: var(--color-on-volt);
  }

  @media (max-width: 1000px) {
    .scene {
      display: none;
    }
  }
</style>
