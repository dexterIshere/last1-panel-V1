<!-- A message, or something the player has to do: a flat tinted fill, an icon, one
     line, and its button on the right. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { IconName } from "$lib/icons";
  import { t } from "$lib/i18n.svelte";
  import type { Snippet } from "svelte";

  let {
    kind = "info",
    icon,
    title,
    children,
    actions,
    onclose,
  }: {
    kind?: "info" | "success" | "warning" | "danger";
    icon?: IconName;
    title?: string;
    children?: Snippet;
    actions?: Snippet;
    /** Shows a cross to dismiss it. */
    onclose?: () => void;
  } = $props();

  const ICONS = { info: "info", success: "coche", warning: "attention", danger: "erreur" } as const;
</script>

<div class="callout callout--{kind}" role={kind === "danger" ? "alert" : "status"}>
  <span class="callout__icon"><Icon name={icon ?? ICONS[kind]} /></span>
  <div class="callout__text">
    {#if title}<strong class="callout__title">{title}</strong>{/if}
    {#if children}<div class="callout__body">{@render children()}</div>{/if}
  </div>
  {#if actions}<div class="callout__actions">{@render actions()}</div>{/if}
  {#if onclose}
    <button class="icon-btn" aria-label={t("Fermer", "Close")} onclick={onclose}><Icon name="croix" size={18} /></button>
  {/if}
</div>

<style>
  .callout {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3) 0.875rem;
    min-height: 4rem;
    padding: var(--space-3) var(--space-3) var(--space-3) 1.125rem;
    background: var(--soft);
  }

  .callout--info {
    --soft: var(--color-surface);
    --accent: var(--color-heading);
  }

  .callout--success {
    --soft: var(--color-volt-soft);
    --accent: var(--color-volt);
  }

  .callout--warning {
    --soft: var(--color-warning-soft);
    --accent: var(--color-warning);
  }

  .callout--danger {
    --soft: var(--color-danger-soft);
    --accent: var(--color-danger);
  }

  .callout__icon {
    flex: none;
    line-height: 0;
    color: var(--accent);
  }

  .callout__text {
    display: grid;
    flex: 1 1 14rem;
    gap: 2px;
    min-width: 0;
  }

  .callout__title {
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .callout__body {
    color: var(--color-text);
  }

  .callout__actions {
    display: flex;
    flex: none;
    gap: var(--space-2);
  }
</style>
