<!-- One setting on a line: icon, name, its choices on the right. What it does sits
     behind the "i", a warning that matters now stays in sight. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { IconName } from "$lib/icons";
  import { t } from "$lib/i18n.svelte";
  import type { Snippet } from "svelte";

  let {
    icon,
    label,
    tag,
    hint,
    warning,
    under = false,
    children,
  }: {
    icon: IconName;
    label: string;
    tag?: string;
    hint?: string;
    warning?: Snippet;
    /** Many choices: always under the name. */
    under?: boolean;
    children: Snippet;
  } = $props();

  const id = $props.id();
  let open = $state(false);
</script>

<div class="setting tile" class:setting--under={under}>
  <div class="setting__line">
    <span class="setting__name"><Icon name={icon} />{label}{#if tag}<span class="badge">{tag}</span>{/if}</span>
    <div class="setting__choice">{@render children()}</div>
    {#if hint}
      <button class="icon-btn" aria-expanded={open} aria-controls="{id}-hint" aria-label={t(`Détails : ${label}`, `Details: ${label}`)} onclick={() => (open = !open)}>
        <Icon name="info" size={20} />
      </button>
    {/if}
  </div>
  {#if warning}<div class="setting__more warn">{@render warning()}</div>{/if}
  {#if open && hint}<p class="setting__more" id="{id}-hint">{hint}</p>{/if}
</div>

<style>
  .setting {
    container-type: inline-size;
  }

  .setting__line {
    display: grid;
    grid-template-columns: 1fr auto 2.5rem;
    align-items: center;
    gap: var(--space-2) var(--space-3);
    min-height: 4rem;
    padding: var(--space-3) var(--space-3) var(--space-3) 1.125rem;
  }

  .setting__name {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  /* no room: the choices go under the name */
  .setting--under .setting__line {
    grid-template-columns: 1fr 2.5rem;
    padding-top: var(--space-2);
  }

  .setting--under .setting__name {
    min-height: 2.5rem;
  }

  .setting--under .setting__choice {
    grid-row: 2;
    grid-column: 1 / -1;
    padding-bottom: var(--space-2);
    padding-left: 2.375rem;
  }

  @container (max-width: 37rem) {
    .setting__line {
      grid-template-columns: 1fr 2.5rem;
      padding-top: var(--space-2);
    }

    .setting__choice {
      grid-row: 2;
      grid-column: 1 / -1;
      padding-left: 2.375rem;
    }
  }

  .setting__more {
    max-width: 46rem;
    padding: 0 1.125rem var(--space-4) 3.5rem;
    color: var(--color-text-muted);
  }

  .setting__more.warn {
    color: var(--color-warning);
  }
</style>
