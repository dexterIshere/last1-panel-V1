<!-- Dialog over the page: native, so the rest of the window is out of reach and
     Escape works. The focus goes back where it was. `kind` alert: a question the
     player has to answer (a click outside doesn't close it). -->
<script lang="ts">
  import type { IconName } from "$lib/icons";
  import Icon from "$lib/components/ui/Icon.svelte";
  import { t } from "$lib/i18n.svelte";
  import type { Snippet } from "svelte";
  import { onMount } from "svelte";

  let {
    title,
    icon,
    kind = "plain",
    size = "normal",
    children,
    actions,
    onclose,
  }: {
    title: string;
    icon?: IconName;
    kind?: "plain" | "alert" | "warning";
    size?: "normal" | "wide" | "large";
    children?: Snippet;
    actions?: Snippet;
    onclose: () => void;
  } = $props();

  const id = $props.id();
  let dialog: HTMLDialogElement;

  onMount(() => {
    const before = document.activeElement;
    dialog.showModal();
    dialog.querySelector<HTMLElement>("[data-first]")?.focus();
    return () => {
      if (before instanceof HTMLElement && before.isConnected) before.focus();
    };
  });
</script>

<dialog
  bind:this={dialog}
  class="veil"
  role={kind === "plain" ? "dialog" : "alertdialog"}
  aria-labelledby="{id}-title"
  aria-describedby={children ? `${id}-body` : undefined}
  oncancel={(e) => {
    e.preventDefault();
    onclose();
  }}
  onpointerdown={(e) => {
    if (kind === "plain" && e.target === dialog) onclose();
  }}
>
  <div class="box box--{size}">
    <h2 id="{id}-title" class:warn={kind === "warning"}>
      {#if icon}<Icon name={icon} size={28} />{/if}{title}
    </h2>
    {#if !actions}
      <button class="icon-btn close" aria-label={t("Fermer", "Close")} onclick={onclose}><Icon name="croix" size={18} /></button>
    {/if}
    {#if children}<div id="{id}-body" class="body">{@render children()}</div>{/if}
    {#if actions}<div class="actions">{@render actions()}</div>{/if}
  </div>
</dialog>

<style>
  .veil {
    position: fixed;
    inset: 0;
    width: 100%;
    max-width: none;
    height: 100%;
    max-height: none;
    margin: 0;
    padding: var(--space-5);
    overflow-y: auto;
    border: 0;
    background: var(--color-scrim);
    color: inherit;
    animation: appear var(--duration-fast) var(--ease-out);
  }

  .veil[open] {
    display: grid;
    place-items: center;
  }

  .veil::backdrop {
    background: transparent;
  }

  .veil:focus-visible {
    box-shadow: none;
  }

  .box {
    position: relative;
    display: grid;
    gap: var(--space-4);
    width: min(30rem, 100%);
    padding: 1.75rem;
    background: var(--color-surface);
  }

  .box--wide {
    width: min(36rem, 100%);
  }

  .box--large {
    width: min(46rem, 100%);
  }

  .close {
    position: absolute;
    top: 0.75rem;
    right: 0.75rem;
  }

  h2 {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
    font-size: 1.375rem;
  }

  h2.warn {
    color: var(--color-warning);
  }

  .body {
    display: grid;
    gap: var(--space-3);
    color: var(--color-text-muted);
  }

  .actions {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-3);
    margin-top: var(--space-2);
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
