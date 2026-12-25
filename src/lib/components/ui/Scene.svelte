<!-- Drawing of a page's state, same objects and cuts as the go-to-linux app and
     windows (docs/DA.md over there): a screen, pixel icons, bands in Volt or in the
     teal of Last1 Panel. Decorative: the title next to it says it. -->
<script lang="ts" module>
  export type SceneName = "ready" | "todo" | "clips";

  // pixel icons, 9 × 9 cells
  const CHECK = "M7 2h2v1h-2zM6 3h2v1h-2zM0 4h2v1h-2zM5 4h2v1h-2zM1 5h2v1h-2zM4 5h2v1h-2zM2 6h3v1h-3zM3 7h1v1h-1z";
  const PAD = "M1 2h7v1h-7zM0 3h2v1h-2zM3 3h4v1h-4zM8 3h1v1h-1zM0 4h1v1h-1zM4 4h5v1h-5zM0 5h2v1h-2zM3 5h3v1h-3zM7 5h2v1h-2zM0 6h9v1h-9zM0 7h3v1h-3zM6 7h3v1h-3zM1 8h1v1h-1zM7 8h1v1h-1z";
  const PLAY = "M2 0h2v1h-2zM2 1h4v1h-4zM2 2h5v1h-5zM2 3h6v1h-6zM2 4h7v1h-7zM2 5h6v1h-6zM2 6h5v1h-5zM2 7h4v1h-4zM2 8h2v1h-2z";
  const SPARK = "M1 0h1v1h-1zM0 1h3v1h-3zM1 2h1v1h-1z";
  // big corner piece, 62 × 62
  const BANDS =
    "M62 62 41 62 41 62 62 41 62 41zM38 62 18 62 18 62 30 50 50 50zM50 50 50 30 62 18 62 18 62 38zM57 20 57 10 62 5 62 5 62 15zM15 62 0 62 0 62 4.5 57.5 19.5 57.5z";

  /** Rectangle with its top-left and bottom-right corners cut at 45°. */
  const cut = (x: number, y: number, w: number, h: number, c: number) =>
    `M${x + c} ${y}H${x + w}V${y + h - c}L${x + w - c} ${y + h}H${x}V${y + c}Z`;
</script>

<script lang="ts">
  let { name }: { name: SceneName } = $props();
</script>

{#snippet glyph(d: string, x: number, y: number, cell: number, kind: string)}
  <path class="s-{kind} s-px" {d} transform="translate({x} {y}) scale({cell})" />
{/snippet}

<svg class="scene" viewBox="0 0 288 144" aria-hidden="true" focusable="false">
  <path class={name === "ready" ? "s-volt" : "s-teal"} d={BANDS} transform="translate(184 36) scale({104 / 62})" />
  <path class="s-frame" d="M98 112h16v10h-16z" />
  <path class="s-frame" d="M80 122h52l8 8h-68z" />
  <path class="s-frame" d={cut(20, 8, 172, 104, 14)} />
  <path class="s-screen" d={cut(28, 16, 156, 88, 8)} />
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
