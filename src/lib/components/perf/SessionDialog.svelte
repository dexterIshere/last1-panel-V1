<!-- A game played, in full: numbers, frame rate over time, what was around it. -->
<script lang="ts">
  import type { GameSession } from "$lib/api/types";
  import FpsChart from "$lib/components/FpsChart.svelte";
  import { nameOf } from "$lib/components/perf/name";
  import { playedAt } from "$lib/components/perf/session";
  import { limitWords } from "$lib/components/perf/words";
  import Dialog from "$lib/components/ui/Dialog.svelte";
  import { percent, t } from "$lib/i18n.svelte";

  let { session, onclose }: { session: GameSession; onclose: () => void } = $props();

  const numbers = $derived([
    // our frame generation sits above the measure: the average isn't known
    { name: t("images/s", "FPS"), value: session.generatedFrames ? "?" : String(session.fpsAverage) },
    { name: t("aux pires moments", "at the worst moments"), value: String(session.fpsOnePercentLow) },
    { name: t("processeur", "processor"), value: percent(session.cpuLoad) },
    { name: t("carte graphique", "graphics card"), value: percent(session.gpuLoad) },
  ]);
</script>

<Dialog title={nameOf(session)} size="large" {onclose}>
  <p>
    {playedAt(session)} · {session.minutes} min{#if limitWords(session.limit)}{" · "}{limitWords(session.limit)}{/if}
  </p>
  <ul class="numbers">
    {#each numbers as number (number.name)}<li><b>{number.value}</b>{number.name}</li>{/each}
  </ul>
  {#if session.timeline.length > 1}
    <FpsChart points={session.timeline} />
  {:else}
    <p>{t("Pas de relevé au fil du temps pour cette partie.", "No over-time record for this game.")}</p>
  {/if}
  {#if session.details.length > 0}
    <ul class="details">
      {#each session.details as detail, i (i)}<li>{detail}</li>{/each}
    </ul>
  {/if}
</Dialog>

<style>
  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .numbers {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(7rem, 1fr));
    gap: var(--space-3);
    font-size: var(--text-sm);
  }

  .numbers b {
    display: block;
    color: var(--color-heading);
    font: var(--weight-display) var(--text-3xl) / 1.1 var(--font-display);
  }

  .details {
    columns: 2;
    column-gap: var(--space-5);
    font-size: var(--text-sm);
    user-select: text;
  }

  .details li::first-letter {
    text-transform: uppercase;
  }

  .details li {
    break-inside: avoid;
    display: block;
    padding: 2px 0;
  }
</style>
