<!-- A line that opens with a click: icon, title, a few words, chevron. Fine settings
     and explanations live in there. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { IconName } from "$lib/icons";
  import { t } from "$lib/i18n.svelte";
  import type { Snippet } from "svelte";

  let {
    title,
    words = "",
    icon,
    open = $bindable(false),
    rows = false,
    children,
  }: {
    title: string;
    words?: string;
    icon: IconName;
    open?: boolean;
    /** Only settings inside (Setting): lined up with the title. */
    rows?: boolean;
    children: Snippet;
  } = $props();

  const id = $props.id();
</script>

<section class="fold tile">
  <button class="tile fold__head" aria-expanded={open} aria-controls="{id}-body" onclick={() => (open = !open)}>
    <Icon name={icon} />
    <span class="fold__title">{title}</span>
    <span class="fold__words">{words}</span>
    <span class="fold__more">{open ? t("Fermer", "Close") : t("Détails", "Details")}</span>
    <Icon name="chevron" size={18} turned={open} />
  </button>
  {#if open}<div class="fold__body" class:fold__body--rows={rows} id="{id}-body">{@render children()}</div>{/if}
</section>

<style>
  .fold__head {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    width: 100%;
    min-height: 4rem;
    padding: var(--space-2) 1.125rem;
    color: var(--color-heading);
  }

  .fold__title {
    flex: none;
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .fold__words {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--color-text-muted);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .fold__more {
    color: var(--color-text-muted);
  }

  .fold__head:hover .fold__more {
    color: var(--color-heading);
  }

  .fold__body {
    display: grid;
    gap: var(--space-4);
    padding: var(--space-2) 1.125rem 1.25rem;
  }

  .fold__body--rows {
    gap: 0;
    padding: 0 0 var(--space-2);
  }
</style>
