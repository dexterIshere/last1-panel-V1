<!-- "Keep these settings?" with auto revert, like on Windows: no answer, a closed
     page or Escape, and the previous settings come back. -->
<script lang="ts">
  import Dialog from "$lib/components/ui/Dialog.svelte";
  import { t } from "$lib/i18n.svelte";
  import { countdown, type Countdown } from "$lib/util/countdown";
  import { onDestroy, onMount } from "svelte";

  let {
    title,
    seconds,
    onkeep,
    onrevert,
  }: { title: string; seconds: number; onkeep: () => void; onrevert: () => void } = $props();

  let left = $state(0);
  let timer: Countdown | undefined;

  onMount(() => {
    left = seconds;
    timer = countdown(seconds, (now) => (left = now), (keep) => (keep ? onkeep : onrevert)());
  });

  onDestroy(() => timer?.stop());
</script>

<Dialog {title} icon="horloge" kind="alert" onclose={() => timer?.answer(false)}>
  <p>
    {t(`Sans réponse, retour en arrière dans ${left} s.`, `Without an answer, going back in ${left} s.`)}
  </p>
  <div class="time" aria-hidden="true"><span style:width="{seconds > 0 ? (left / seconds) * 100 : 0}%"></span></div>
  {#snippet actions()}
    <button class="btn" onclick={() => timer?.answer(false)}>{t("Revenir en arrière", "Go back")}</button>
    <button class="btn btn--primary" data-first onclick={() => timer?.answer(true)}>{t("Garder", "Keep")}</button>
  {/snippet}
</Dialog>

<style>
  .time {
    height: 4px;
    background: var(--color-border);
  }

  .time span {
    display: block;
    height: 100%;
    background: var(--color-heading);
    transition: width var(--duration-fast) linear;
  }
</style>
