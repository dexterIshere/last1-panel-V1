<!-- One choice among a few, all in sight: a button each, the current one in white (a
     lighter gray for the default: what the player changed stands out). Past `most`
     choices, a list. Arrows move between the buttons. -->
<script lang="ts" generics="T extends string | number | null">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { IconName } from "$lib/icons";
  import { arrows } from "$lib/util/arrows";

  interface Option {
    value: T;
    label: string;
    icon?: IconName;
    /** A word next to it (the best one, advised...). */
    mark?: string;
    /** The default: nothing was changed here. */
    quiet?: boolean;
  }

  let {
    options,
    value,
    label,
    disabled = false,
    most = 5,
    onchoose,
  }: {
    options: Option[];
    value: T;
    label: string;
    disabled?: boolean;
    most?: number;
    onchoose: (value: T) => void;
  } = $props();

  const current = $derived(options.findIndex((option) => option.value === value));

  function pick(select: HTMLSelectElement) {
    const chosen = options[select.selectedIndex];
    // the list follows `value`: a choice refused by a warning goes back by itself
    select.selectedIndex = current;
    if (chosen && chosen.value !== value) onchoose(chosen.value);
  }
</script>

{#if options.length > most}
  <select aria-label={label} {disabled} onchange={(e) => pick(e.currentTarget)}>
    {#each options as option, i (option.value)}
      <option value={i} selected={i === current}>{option.label}{option.mark ? ` · ${option.mark}` : ""}</option>
    {/each}
  </select>
{:else}
  <div class="choices" role="radiogroup" aria-label={label} use:arrows={"[role=radio]"}>
    {#each options as option, i (option.value)}
      <button
        class="choice"
        class:choice--quiet={option.quiet}
        role="radio"
        aria-checked={i === current}
        tabindex={i === Math.max(0, current) ? 0 : -1}
        {disabled}
        onclick={() => i !== current && onchoose(option.value)}
      >
        {#if option.icon}<Icon name={option.icon} size={18} />{/if}{option.label}{#if option.mark}<span class="choice__mark">{option.mark}</span>{/if}
      </button>
    {/each}
  </div>
{/if}

<style>
  select {
    min-width: 11rem;
  }

  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
  }

  .choice {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    min-height: 2.5rem;
    padding: 0 0.875rem;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    background: var(--color-surface-raised);
    color: var(--color-text-muted);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background var(--duration-fast) var(--ease-out),
      color var(--duration-fast) var(--ease-out);
  }

  .choice:focus-visible {
    z-index: 1;
  }

  .choice:hover:not(:disabled) {
    background: var(--color-surface-hover);
    color: var(--color-heading);
  }

  .choice[aria-checked="true"] {
    background: var(--color-heading);
    color: var(--color-bg);
    font-weight: 600;
  }

  .choice[aria-checked="true"]:hover:not(:disabled) {
    background: var(--color-heading);
    color: var(--color-bg);
  }

  .choice--quiet[aria-checked="true"],
  .choice--quiet[aria-checked="true"]:hover:not(:disabled) {
    background: var(--color-border-strong);
    color: var(--color-heading);
  }

  .choice:disabled {
    cursor: not-allowed;
    opacity: 0.45;
  }

  .choice__mark {
    font-size: var(--text-xs);
    font-weight: 500;
    opacity: 0.75;
  }

  @media (forced-colors: active) {
    .choice[aria-checked="true"] {
      border-color: Highlight;
    }
  }
</style>
