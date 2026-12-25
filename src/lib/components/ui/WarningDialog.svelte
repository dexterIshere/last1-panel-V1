<!-- Something to accept first: a risky setting, or something that can't be undone
     (Cancel is the default). -->
<script lang="ts">
  import Dialog from "$lib/components/ui/Dialog.svelte";
  import type { IconName } from "$lib/icons";
  import { t } from "$lib/i18n.svelte";
  import type { Snippet } from "svelte";

  let {
    title,
    confirmLabel,
    icon = "attention",
    danger = true,
    children,
    onconfirm,
    oncancel,
  }: {
    title: string;
    confirmLabel: string;
    icon?: IconName;
    /** Red button (deletes, risky). Otherwise the page's main action. */
    danger?: boolean;
    children?: Snippet;
    onconfirm: () => void;
    oncancel: () => void;
  } = $props();
</script>

<Dialog {title} {icon} kind={icon === "attention" ? "warning" : "alert"} size="wide" {children} onclose={oncancel}>
  {#snippet actions()}
    <button class="btn" data-first onclick={oncancel}>{t("Annuler", "Cancel")}</button>
    <button class="btn" class:btn--danger={danger} class:btn--primary={!danger} onclick={onconfirm}>{confirmLabel}</button>
  {/snippet}
</Dialog>
