<!-- What's new in the version that just got installed: one line, opened by a click,
     until the player closes it. -->
<script lang="ts">
  import { api } from "$lib/api/ipc";
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { News } from "$lib/api/types";
  import { t } from "$lib/i18n.svelte";
  import { spoken } from "$lib/state/spoken";
  import { onMount } from "svelte";

  let news = $state<News | null>(null);
  let open = $state(false);

  onMount(() =>
    spoken(async (again) => {
      if (!again || news) news = await api.news();
    }),
  );

  function close() {
    news = null;
    api.dismissNews().catch(() => undefined);
  }
</script>

{#if news}
  <section class="news tile" aria-label={t("Nouveautés", "What's new")}>
    <div class="news__head">
      <button class="tile news__open" aria-expanded={open} onclick={() => (open = !open)}>
        <Icon name="signal" />
        <strong>{t("Nouveautés", "What's new")}</strong>
        <span class="muted">{t(`version ${news.version}`, `version ${news.version}`)}</span>
        <Icon name="chevron" size={18} turned={open} />
      </button>
      <button class="icon-btn" onclick={close} aria-label={t("Fermer", "Close")}><Icon name="croix" size={18} /></button>
    </div>
    {#if open}
      <ul>
        {#each news.notes as note, i (i)}<li>{note}</li>{/each}
      </ul>
    {/if}
  </section>
{/if}

<style>
  .news__head {
    display: flex;
    align-items: center;
    padding-right: var(--space-3);
  }

  .news__open {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 0.875rem;
    min-height: 3.5rem;
    padding: 0 1.125rem;
    color: var(--color-heading);
  }

  ul {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: var(--space-1) 1.125rem 1.125rem 3.5rem;
    color: var(--color-text);
    list-style: none;
  }
</style>
