<!-- A game played: its cover, its frame rate in big. A click shows the rest. -->
<script lang="ts">
  import type { GameSession } from "$lib/api/types";
  import Cover from "$lib/components/Cover.svelte";
  import { nameOf } from "$lib/components/perf/name";
  import { playedAt } from "$lib/components/perf/session";
  import { limitWords } from "$lib/components/perf/words";
  import { t } from "$lib/i18n.svelte";

  let { session, onopen }: { session: GameSession; onopen: () => void } = $props();

  const name = $derived(nameOf(session));
</script>

<button class="tile session" data-tile onclick={onopen}>
  <span class="session__cover"><Cover appId={session.game?.appId} {name} /></span>
  <span class="session__text">
    <span class="session__name">{name}</span>
    <span class="session__fps">
      {#if session.generatedFrames}
        <b>{session.fpsOnePercentLow}</b> {t("aux pires moments", "at the worst moments")}
      {:else}
        <b>{session.fpsAverage}</b> {t("images/s", "FPS")}
      {/if}
    </span>
    <span class="session__limit">{limitWords(session.limit)}</span>
    <span class="session__when">{playedAt(session)} · {session.minutes} min</span>
  </span>
</button>

<style>
  .session {
    display: flex;
    align-items: stretch;
    gap: var(--space-4);
    width: 100%;
  }

  .session__cover {
    flex: none;
    width: 6rem;
  }

  /* the tile decides of the height, the cover follows */
  .session__cover :global(.cover) {
    min-height: 100%;
  }

  .session__text {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    padding: var(--space-3) var(--space-3) var(--space-3) 0;
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .session__name {
    overflow: hidden;
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .session__fps {
    margin: 0.375rem 0 0.25rem;
  }

  .session__fps b {
    color: var(--color-heading);
    font: var(--weight-display) 2.25rem / 1 var(--font-display);
  }

  .session__limit {
    color: var(--color-text);
  }

  .session__when {
    margin-top: auto;
    white-space: nowrap;
  }
</style>
