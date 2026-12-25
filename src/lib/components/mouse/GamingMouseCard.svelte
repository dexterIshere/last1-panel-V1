<!-- A gaming mouse: its drawing, its DPI stages as big buttons (the white one is in use,
     and the slider changes that one), its polling rate. -->
<script lang="ts">
  import type { GamingMouse } from "$lib/api/types";
  import MouseDrawing from "$lib/components/mouse/MouseDrawing.svelte";
  import Choices from "$lib/components/ui/Choices.svelte";
  import Slider from "$lib/components/ui/Slider.svelte";
  import { num, t } from "$lib/i18n.svelte";
  import { dpiStops, type MouseDraft } from "$lib/mouse";
  import { arrows } from "$lib/util/arrows";

  let { mouse, draft = $bindable() }: { mouse: GamingMouse; draft: MouseDraft } = $props();

  const id = $props.id();
  // the stops stay the same while the slider moves
  const stops = $derived(dpiStops(mouse.dpiChoices, mouse.stages[draft.active]?.dpi ?? draft.dpis[draft.active]));
  const at = $derived(Math.max(0, stops.findIndex((dpi) => dpi >= draft.dpis[draft.active])));
  const best = $derived(Math.max(...mouse.rateChoices));
</script>

<section class="card tile on-raised" aria-labelledby="{id}-name">
  <div class="drawing"><MouseDrawing stages={draft.dpis.length} active={draft.active} /></div>
  <div class="settings">
    <h2 id="{id}-name">{mouse.name}</h2>
    {#if draft.dpis.length > 0}
      <div class="stages" role="radiogroup" aria-label={t("Paliers de DPI", "DPI stages")} use:arrows={"[role=radio]"}>
        {#each draft.dpis as dpi, index (index)}
          <button role="radio" aria-checked={index === draft.active} tabindex={index === draft.active ? 0 : -1} onclick={() => (draft.active = index)}>
            <b>{num(dpi)}</b>
            <span>DPI</span>
          </button>
        {/each}
      </div>
      {#if stops.length > 1}
        <Slider
          label={t("Changer ce palier", "Change this stage")}
          value={at}
          min={0}
          max={stops.length - 1}
          format={(i) => `${num(stops[Math.round(i)] ?? 0)} DPI`}
          hint={t("Le palier en blanc est celui de départ. Le bouton DPI de la souris passe de l'un à l'autre.", "The white stage is the starting one. The mouse's DPI button goes from one to the next.")}
          oninput={(i) => (draft.dpis[draft.active] = stops[Math.round(i)])}
        />
      {/if}
    {/if}
    {#if mouse.rateChoices.length > 1 && draft.rate !== null}
      <div class="rate">
        <span>{t("Réactivité", "Response")}</span>
        <Choices
          label={t("Réactivité", "Response")}
          value={draft.rate}
          options={mouse.rateChoices.map((hz) => ({ value: hz, label: `${num(hz)} Hz`, mark: hz === best ? t("la plus rapide", "fastest") : undefined }))}
          onchoose={(hz) => (draft.rate = hz)}
        />
      </div>
    {/if}
  </div>
</section>

<style>
  .card {
    display: grid;
    grid-template-columns: clamp(9rem, 20vw, 13rem) minmax(0, 1fr);
    align-items: center;
    gap: clamp(1rem, 3vw, 2.5rem);
    padding: 1.5rem;
  }

  .settings {
    display: grid;
    gap: var(--space-4);
  }

  h2 {
    font-size: 1.375rem;
  }

  .stages {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(4.5rem, 1fr));
    gap: 2px;
  }

  .stages button {
    display: grid;
    align-content: center;
    min-height: 4.5rem;
    padding: var(--space-2) 0;
    border: 0;
    background: var(--color-surface-raised);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    text-align: center;
    cursor: pointer;
    transition: background var(--duration-fast) var(--ease-out);
  }

  .stages button:focus-visible {
    z-index: 1;
  }

  .stages button:hover {
    background: var(--color-border);
  }

  b {
    color: var(--color-text);
    font: var(--weight-display) clamp(1.125rem, 1.9vw, 1.375rem) / 1.2 var(--font-display);
  }

  .stages [aria-checked="true"],
  .stages [aria-checked="true"]:hover {
    background: var(--color-heading);
    color: var(--color-bg);
  }

  [aria-checked="true"] b {
    color: var(--color-bg);
  }

  .rate {
    display: grid;
    gap: var(--space-2);
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .rate :global(.choices) {
    font-size: var(--text-base);
  }
</style>
