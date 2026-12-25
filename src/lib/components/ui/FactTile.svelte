<!-- A number to read at a glance: its icon, the value in big, what it is. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { IconName } from "$lib/icons";

  let { icon, value, label, detail = "" }: { icon: IconName; value: string; label: string; detail?: string } = $props();
</script>

<div class="fact tile">
  <Icon name={icon} size={40} />
  <span class="text">
    <strong>{value}</strong>
    <span>{label}</span>
    <span class="detail">{detail}</span>
  </span>
</div>

<style>
  .fact {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: var(--space-4);
    min-width: 0;
    padding: var(--space-4);
    color: var(--color-heading);
  }

  .text {
    display: grid;
    color: var(--color-text-muted);
  }

  .text > * {
    overflow-wrap: anywhere;
  }

  strong {
    margin-bottom: 0.25rem;
    color: var(--color-heading);
    font: var(--weight-display) clamp(1.25rem, 1.75vw, 1.5rem) / 1.2 var(--font-display);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  .detail {
    min-height: 1.5em;
    color: var(--color-text-faint);
    font-size: var(--text-xs);
  }
</style>
