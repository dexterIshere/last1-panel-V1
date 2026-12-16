<!-- Page header: big title (uppercased by CSS, " / " in the title becomes a line
     break), a sentence of explanation, actions. `pill` is the three-heart pill
     at the end of the title's first line (first screen only). -->
<script lang="ts">
  import type { Snippet } from "svelte";
  import PixelPill from "$lib/components/ui/PixelPill.svelte";

  let { title, lead, actions, pill = false }: { title: string; lead: string; actions?: Snippet; pill?: boolean } = $props();

  /** Title lines, split on " / " (docs/refonte/textes-panel.md). */
  const lines = $derived(title.split(" / "));
  /** Last word of the first line sticks with the pill. */
  const first = $derived.by(() => {
    const at = lines[0].lastIndexOf(" ");
    return at < 0 ? ["", lines[0]] : [lines[0].slice(0, at + 1), lines[0].slice(at + 1)];
  });
</script>

<header class="head">
  <div class="head__text">
    <h1 class="display-title">
      {#each lines as line, index (index)}
        {#if index > 0}<br />{/if}
        {#if index === 0 && pill}{first[0]}<span class="nowrap">{first[1]} <PixelPill /></span>{:else}{line}{/if}
      {/each}
    </h1>
    <p class="muted">{lead}</p>
  </div>
  {#if actions}<div class="head__actions">{@render actions()}</div>{/if}
</header>

<style>
  /* narrow window or longer english text: actions wrap under the sentence
     instead of overflowing the window */
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    justify-content: space-between;
    gap: var(--space-4) var(--space-5);
  }

  .head__text {
    flex: 1 1 26rem;
    min-width: 0;
  }

  h1 {
    margin-bottom: var(--space-2);
  }

  p {
    max-width: 44rem;
  }

  .head__actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }
</style>
