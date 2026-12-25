<!-- The screens where they stand on the desk, to scale. A click (or the arrows) picks
     one: it turns white. -->
<script lang="ts">
  import type { Output } from "$lib/api/types";
  import Icon from "$lib/components/ui/Icon.svelte";
  import { num, t } from "$lib/i18n.svelte";
  import { places } from "$lib/screens";
  import { arrows } from "$lib/util/arrows";

  let { outputs, selected, onpick }: { outputs: Output[]; selected: string; onpick: (name: string) => void } = $props();

  const plan = $derived(places(outputs));
  const mode = (o: Output) =>
    !o.enabled
      ? t("Éteint", "Off")
      : o.currentMode
        ? `${o.currentMode.width} × ${o.currentMode.height} · ${num(Math.round(o.currentMode.refreshMhz / 1000))} Hz`
        : "";
</script>

<div class="stage">
  <div class="plan" role="radiogroup" aria-label={t("Écrans", "Screens")} style:aspect-ratio="{plan.width} / {plan.height}" style:--ratio={plan.width / plan.height} use:arrows={"[role=radio]"}>
    {#each plan.screens as place (place.name)}
      {@const output = outputs.find((o) => o.name === place.name)!}
      {@const on = place.name === selected}
      <button
        role="radio"
        aria-checked={on}
        tabindex={on ? 0 : -1}
        class:off={!output.enabled}
        style:left="{(place.x / plan.width) * 100}%"
        style:top="{(place.y / plan.height) * 100}%"
        style:width="{(place.width / plan.width) * 100}%"
        style:height="{(place.height / plan.height) * 100}%"
        onclick={() => onpick(place.name)}
      >
        <span class="screen"><span class="glass">
          <svg class="light" viewBox="0 0 160 90" preserveAspectRatio="none" aria-hidden="true"><path d="M96 0h40l-90 90h-40zM150 0h10v8l-82 82h-18z" /></svg>
          <strong>{output.label}</strong>
          <span class="words">{mode(output)}</span>
          {#if output.primary && outputs.length > 1}<span class="main"><Icon name="bureau" size={18} /><span class="sr-only">{t("Écran principal", "Main screen")}</span></span>{/if}
        </span></span>
      </button>
    {/each}
  </div>
</div>

<style>
  .stage {
    display: grid;
    place-items: center;
    padding: var(--space-2) 0;
  }

  .plan {
    position: relative;
    /* as big as the height allows, never wider than the page */
    width: min(100%, clamp(11rem, 32vh, 19rem) * var(--ratio));
  }

  button {
    position: absolute;
    padding: 3px;
    border: 0;
    background: transparent;
    cursor: pointer;
  }

  /* a frame, its glass and the light on it: the shape of the "ecran" icon */
  .screen {
    display: block;
    width: 100%;
    height: 100%;
    padding: 0.5rem;
    background: var(--color-border);
    clip-path: var(--shape-cut);
    transition: background var(--duration-fast) var(--ease-out);
  }

  .glass {
    --cut: 0.625rem;
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    padding: var(--space-2);
    overflow: hidden;
    background: var(--color-surface);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    text-align: center;
    clip-path: var(--shape-cut);
  }

  .light {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    fill: var(--color-surface-raised);
  }

  strong,
  .words {
    position: relative;
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  strong {
    color: var(--color-text);
    font-size: var(--text-lg);
  }

  button:hover .screen {
    background: var(--color-border-strong);
  }

  .off .light {
    display: none;
  }

  [aria-checked="true"] .screen,
  [aria-checked="true"]:hover .screen {
    background: var(--color-heading);
  }

  [aria-checked="true"] strong {
    color: var(--color-heading);
  }

  [aria-checked="true"] .words {
    color: var(--color-text);
  }

  .main {
    position: absolute;
    top: var(--space-3);
    right: var(--space-3);
    line-height: 0;
  }
</style>
