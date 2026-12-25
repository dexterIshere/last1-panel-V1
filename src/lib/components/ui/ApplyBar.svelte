<!-- Stuck to the bottom of the page, only once something changed: Cancel puts
     everything back, Apply does it. For what isn't safe to do on the spot. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { t } from "$lib/i18n.svelte";

  let {
    shown,
    busy = false,
    message = t("Pas encore appliqué", "Not applied yet"),
    applyLabel = t("Appliquer", "Apply"),
    error = null,
    oncancel,
    onapply,
  }: {
    shown: boolean;
    busy?: boolean;
    message?: string;
    applyLabel?: string;
    error?: string | null;
    oncancel: () => void;
    onapply: () => void;
  } = $props();
</script>

{#if shown}
  <div class="bar on-raised" role="region" aria-label={t("Changements", "Changes")}>
    <p class="bar__text" class:bar__text--error={error} role={error ? "alert" : "status"}>
      {#if error}<Icon name="erreur" size={20} />{/if}{error ?? message}
    </p>
    <button class="btn" disabled={busy} onclick={oncancel}>{t("Annuler", "Cancel")}</button>
    <button class="btn btn--primary" disabled={busy} onclick={onapply}>{#if busy}<Spinner />{/if}{applyLabel}</button>
  </div>
{/if}

<style>
  .bar {
    position: sticky;
    bottom: 0;
    z-index: 2;
    display: flex;
    align-items: center;
    gap: var(--space-3);
    margin-top: auto;
    padding: var(--space-3) var(--space-3) var(--space-3) 1.125rem;
    background: var(--color-surface-raised);
    animation: rise var(--duration-fast) var(--ease-out);
  }

  /* covers the page's bottom margin, so nothing scrolls under the bar */
  .bar::after {
    content: "";
    position: absolute;
    top: 100%;
    right: 0;
    left: 0;
    height: var(--space-5);
    background: var(--color-bg);
  }

  .bar__text {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
    color: var(--color-heading);
    font-weight: 500;
  }

  .bar__text--error {
    color: var(--color-danger);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(0.5rem);
    }
  }
</style>
