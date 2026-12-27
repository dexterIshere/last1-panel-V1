<!-- The last game played, as Steam shows it. Decorative: the title next to it says the rest. -->
<script lang="ts">
  import { pictures } from "$lib/state/pictures.svelte";

  pictures.askScene();
  const picture = $derived(pictures.scene());
</script>

<div class="picture" aria-hidden="true">
  {#if picture}<img src={picture} alt="" draggable="false" />{/if}
</div>

<style>
  .picture {
    flex: 0 1 26rem;
    width: 26rem;
    max-width: 100%;
    min-width: 0;
    aspect-ratio: 2 / 1;
    background: var(--color-surface-raised);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    animation: appear var(--duration-fast) var(--ease-out);
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
