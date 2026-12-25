<!-- Top of a page: its title in capitals (by CSS), one short sentence at most, and
     what goes on the right (search, state). -->
<script lang="ts">
  import type { Snippet } from "svelte";

  let { title, lead, children }: { title: string; lead?: string; children?: Snippet } = $props();
</script>

<header class="head">
  <div class="head__text">
    <h1 class="display-title">{title}</h1>
    {#if lead}<p>{lead}</p>{/if}
  </div>
  {#if children}<div class="head__side">{@render children()}</div>{/if}
</header>

<style>
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3) var(--space-5);
    min-height: 2.75rem;
  }

  .head__text {
    display: grid;
    gap: var(--space-2);
  }

  p {
    color: var(--color-text-muted);
    font-size: 0.9375rem;
  }

  .head__side {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
  }
</style>
