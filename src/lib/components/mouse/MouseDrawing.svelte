<!-- The mouse, in the style of the other drawings: flat shapes cut at 45°. Its lights
     show the DPI stages, the lit one is the one in use. Decorative. -->
<script lang="ts">
  import { BANDS, SPARK, cut } from "$lib/shapes";

  let { stages = 0, active = 0 }: { stages?: number; active?: number } = $props();

  const lights = $derived(Array.from({ length: Math.min(stages, 6) }, (_, i) => i));
</script>

<svg viewBox="0 0 200 240" aria-hidden="true" focusable="false">
  <path class="teal" d={BANDS} transform="translate(116 156) scale({84 / 62})" />
  <!-- cable, buttons around the wheel, body, side buttons -->
  <path class="dark" d="M97 0h6v26h-6z" />
  <path class="edge" d="M86 22H76L42 56V102H96V82H86zM114 22H124L158 56V102H104V82H114z" />
  <path class="edge" d="M42 110H158V198L128 228H72L42 198z" />
  <path class="dark" d="M30 118L38 110V138H30zM30 144H38V172L30 164z" />
  <path class="white" d={cut(91, 32, 18, 44, 5)} />
  <path class="dark" d="M91 45h18v4h-18zM91 53h18v4h-18zM91 61h18v4h-18z" />
  {#each lights as i (i)}
    <path class={i === active ? "volt" : "dark"} d={cut(94, 126 + i * 16, 12, 12, 3)} />
  {/each}
  <path class="white" d={SPARK} transform="translate(176 34) scale(4)" />
  <path class="teal" d={SPARK} transform="translate(12 196) scale(3)" />
</svg>

<style>
  svg {
    display: block;
    width: 100%;
  }

  .edge {
    fill: var(--color-border-strong);
  }

  .dark {
    fill: var(--color-border);
  }

  .edge ~ .dark {
    fill: var(--color-surface-raised);
  }

  .white {
    fill: var(--color-heading);
  }

  .volt {
    fill: var(--color-volt);
  }

  .teal {
    fill: var(--color-panel);
  }
</style>
