<!-- Icon of the shared family, in the color of the text around it. Decorative:
     the name is always written, or on the button (aria-label). -->
<script lang="ts">
  import { icon, type IconName } from "$lib/icons";

  let { name, size = 24, turned = false }: { name: IconName; size?: number; turned?: boolean } = $props();
</script>

<span class="icon" class:icon--turned={turned} style:width="{size}px" style:height="{size}px" aria-hidden="true">{@html icon(name)}</span>

<style>
  .icon {
    display: inline-block;
    flex: none;
    line-height: 0;
    transition: transform var(--duration-fast) var(--ease-out);
  }

  /* a chevron pointing down: open */
  .icon--turned {
    transform: rotate(90deg);
  }

  .icon :global(svg) {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
