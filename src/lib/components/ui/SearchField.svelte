<!-- Search of a page: typing anywhere on it lands here, Escape empties it. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import { t } from "$lib/i18n.svelte";
  import { typed } from "$lib/util/find";

  let { query = $bindable(), placeholder, onenter }: { query: string; placeholder: string; onenter?: () => void } = $props();

  let input: HTMLInputElement;
</script>

<!-- the field takes the focus before the letter is written: it goes in -->
<svelte:window onkeydown={(e) => typed(e) && input.focus()} />

<label class="search">
  <Icon name="loupe" size={20} />
  <input
    bind:this={input}
    type="search"
    {placeholder}
    aria-label={placeholder}
    bind:value={query}
    onkeydown={(e) => {
      if (e.key === "Enter") onenter?.();
      if (e.key !== "Escape") return;
      e.preventDefault();
      query = "";
    }}
  />
  {#if query}
    <button class="icon-btn" aria-label={t("Effacer", "Clear")} onclick={() => ((query = ""), input.focus())}><Icon name="croix" size={18} /></button>
  {/if}
</label>

<style>
  .search {
    position: relative;
    display: block;
    width: 21rem;
    max-width: 100%;
    color: var(--color-text-muted);
  }

  .search > :global(.icon) {
    position: absolute;
    top: 50%;
    left: 0.875rem;
    transform: translateY(-50%);
    pointer-events: none;
  }

  input {
    width: 100%;
    min-height: 3rem;
    padding: 0 2.75rem;
  }

  .search .icon-btn {
    position: absolute;
    top: 0.25rem;
    right: 0.25rem;
  }
</style>
