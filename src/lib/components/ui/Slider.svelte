<!-- Slider with its name, its value and a tick at the default value. What it does sits
     behind the "i". -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import { t } from "$lib/i18n.svelte";

  let {
    label,
    value = $bindable(),
    min,
    max,
    step = 1,
    defaultValue,
    format = (v: number) => String(v),
    disabled = false,
    hint,
    oninput,
    onchange,
  }: {
    label: string;
    value: number;
    min: number;
    max: number;
    step?: number;
    defaultValue?: number;
    format?: (value: number) => string;
    disabled?: boolean;
    hint?: string | null;
    oninput?: (value: number) => void;
    onchange?: (value: number) => void;
  } = $props();

  const id = $props.id();
  let open = $state(false);
  /** Filled part (0 to 1), up to the center of the thumb. */
  const fill = $derived(Math.min(1, Math.max(0, (value - min) / (max - min))));
  const mark = $derived(defaultValue === undefined ? null : `calc(0.5rem + (100% - 1rem) * ${(defaultValue - min) / (max - min)})`);
</script>

<div class="slider">
  <div class="slider__head">
    <label for="{id}-input">{label}</label>
    {#if hint}
      <button class="icon-btn" aria-expanded={open} aria-controls="{id}-hint" aria-label={t(`Détails : ${label}`, `Details: ${label}`)} onclick={() => (open = !open)}>
        <Icon name="info" size={18} />
      </button>
    {/if}
    <output for="{id}-input">{format(value)}</output>
  </div>
  <div class="track" class:track--disabled={disabled}>
    <span class="track__rail" aria-hidden="true"><span class="track__fill" style:--fill={fill}></span></span>
    {#if mark}<span class="track__default" style:left={mark} aria-hidden="true"></span>{/if}
    <input
      id="{id}-input"
      type="range"
      {min}
      {max}
      {step}
      {disabled}
      aria-valuetext={format(value)}
      bind:value
      oninput={() => oninput?.(value)}
      onchange={() => onchange?.(value)}
    />
  </div>
  {#if open && hint}<p id="{id}-hint">{hint}</p>{/if}
</div>

<style>
  .slider {
    display: grid;
    /* the explanation open next to it doesn't stretch it */
    align-content: start;
  }

  .slider__head {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    min-height: 2.5rem;
    color: var(--color-heading);
    font-size: 0.9375rem;
  }

  label {
    font-weight: 600;
  }

  output {
    margin-left: auto;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }

  p {
    color: var(--color-text-muted);
  }

  .track {
    position: relative;
  }

  /* track: gray rail, white fill up to the thumb's center (1rem) */
  .track__rail {
    position: absolute;
    top: 50%;
    right: 0;
    left: 0;
    height: 4px;
    background: var(--color-border-strong);
    transform: translateY(-50%);
    pointer-events: none;
  }

  .track__fill {
    display: block;
    width: calc(0.5rem + (100% - 1rem) * var(--fill));
    height: 100%;
    background: var(--color-heading);
  }

  .track--disabled .track__rail {
    opacity: 0.45;
  }

  .track input {
    position: relative;
    z-index: 1;
  }

  .track__default {
    position: absolute;
    top: 50%;
    width: 2px;
    height: 0.75rem;
    margin-left: -1px;
    background: var(--color-text-faint);
    transform: translateY(-50%);
    pointer-events: none;
  }
</style>
