<!-- On every page while Steam compiles shaders (games stutter meanwhile): which game,
     how far along, when it'll be done. Then "ready" for a few seconds. One line and a
     bar, the rest behind the chevron. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Progress from "$lib/components/ui/Progress.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import type { Precache } from "$lib/api/types";
  import { num, percent, t } from "$lib/i18n.svelte";
  import { repeat } from "$lib/util/timer";
  import { onMount } from "svelte";

  let precache = $state<Precache | null>(null);
  /** Compile that just stopped (shown 15 s): done, or paused by Steam (it
   * picks it back up later). */
  let stopped = $state<{ game: string | null; ratio: number | null } | null>(null);
  /** Progress samples (time, fraction) for the time left. */
  let samples: { at: number; ratio: number }[] = [];
  let remaining = $state<number | null>(null);
  /** CPU time samples (time, hundredths of a second). Busy cores prove the
   * compile is moving even with no percentage. */
  let cpuSamples: { at: number; ticks: number }[] = [];
  let cores = $state<number | null>(null);
  /** Nothing moved for two minutes. */
  let stalled = $state(false);
  let speeding = $state(false);
  let speedError = $state<string | null>(null);
  let open = $state(false);
  let stoppedTimer: ReturnType<typeof setTimeout> | undefined;

  const ratio = $derived(
    precache?.done != null && precache.total ? Math.min(1, precache.done / precache.total) : null,
  );

  async function poll() {
    let next: Precache | null;
    try {
      next = await api.shaderPrecache();
    } catch {
      return;
    }
    if (!next) {
      if (precache) {
        stopped = { game: precache.game, ratio };
        clearTimeout(stoppedTimer);
        stoppedTimer = setTimeout(() => (stopped = null), 15_000);
      }
      precache = null;
      samples = [];
      cpuSamples = [];
      cores = null;
      stalled = false;
      remaining = null;
      return;
    }
    if (precache?.game !== next.game) {
      samples = [];
      cpuSamples = [];
    }
    precache = next;
    stopped = null;
    const now = Date.now();
    cpuSamples.push({ at: now, ticks: next.cpuTicks });
    cpuSamples = cpuSamples.filter((s) => now - s.at <= 150_000);
    const busy = (since: number) => {
      const window = cpuSamples.filter((s) => now - s.at <= since);
      const first = window[0];
      const last = window[window.length - 1];
      // a process exiting drops the total, don't show a bogus number
      return last.at - first.at >= 6_000 && last.ticks >= first.ticks
        ? (last.ticks - first.ticks) / 100 / ((last.at - first.at) / 1000)
        : null;
    };
    cores = busy(30_000);
    const quiet = busy(120_000);
    stalled = quiet !== null && now - cpuSamples[0].at >= 115_000 && quiet < 0.05;
    if (next.done != null && next.total) {
      samples.push({ at: now, ratio: Math.min(1, next.done / next.total) });
      // speed over the last two minutes, it varies a lot between games
      samples = samples.filter((s) => now - s.at <= 120_000);
      const first = samples[0];
      const last = samples[samples.length - 1];
      const speed = (last.ratio - first.ratio) / (last.at - first.at);
      remaining = last.at - first.at >= 15_000 && speed > 0 ? (1 - last.ratio) / speed : null;
    }
  }

  /** Closes and reopens Steam with every core, the compile picks back up. */
  async function speedUp() {
    speeding = true;
    speedError = null;
    try {
      await api.speedUpShaders();
    } catch (e) {
      speedError = errorMessage(e);
    } finally {
      speeding = false;
    }
  }

  /** "52 min", "1 h 05". */
  function since(seconds: number): string {
    const minutes = Math.floor(seconds / 60);
    if (minutes < 1) return t("moins d'une minute", "less than a minute");
    if (minutes < 60) return `${minutes} min`;
    return `${Math.floor(minutes / 60)} h ${(minutes % 60).toString().padStart(2, "0")}`;
  }

  function duration(ms: number): string {
    const minutes = Math.ceil(ms / 60_000);
    if (minutes <= 1) return t("moins d'une minute", "less than a minute");
    if (minutes < 60) return t(`environ ${minutes} min`, `about ${minutes} min`);
    const hours = Math.floor(minutes / 60);
    const rest = (minutes % 60).toString().padStart(2, "0");
    return t(`environ ${hours} h ${rest}`, `about ${hours} h ${rest}`);
  }

  const words = $derived(
    stalled
      ? t("Plus rien ne bouge depuis 2 minutes", "Nothing has moved for 2 minutes")
      : remaining !== null
        ? t(`Fini dans ${duration(remaining)}`, `Done in ${duration(remaining)}`)
        : t("Mieux vaut attendre pour jouer", "Better wait before playing"),
  );

  onMount(() => {
    // behind a game nothing is read, except to follow a compile already shown
    const stop = repeat(poll, () => (precache ? { active: 3_000, behind: 10_000 } : { active: 5_000, behind: 0 }));
    return () => {
      stop();
      clearTimeout(stoppedTimer);
    };
  });
</script>

{#if precache}
  <section class="banner tile" role="status">
    <div class="banner__head">
      <Icon name="horloge" />
      <div class="banner__text">
        <strong>
          {precache.game ? t(`Steam prépare ${precache.game}`, `Steam is getting ${precache.game} ready`) : t("Steam prépare vos jeux", "Steam is getting your games ready")}
        </strong>
        <span class:warn={stalled} class:muted={!stalled}>{words}</span>
      </div>
      {#if ratio !== null}<span class="banner__percent">{percent(Math.floor(ratio * 100))}</span>{/if}
      {#if precache.restartToSpeedUp}
        <button class="btn" onclick={speedUp} disabled={speeding}>
          {#if speeding}<Spinner />{t("Relance de Steam…", "Restarting Steam…")}{:else}{t("Accélérer", "Speed up")}{/if}
        </button>
      {/if}
      <button class="icon-btn" aria-expanded={open} aria-label={t("Détails", "Details")} onclick={() => (open = !open)}>
        <Icon name="chevron" size={18} turned={open} />
      </button>
    </div>
    {#if speedError}<p class="banner__more warn">{speedError}</p>{/if}
    {#if open}
      <div class="banner__more">
        <p>
          {t(
            "Après une mise à jour d'un jeu ou du pilote, Steam traite ses shaders Vulkan : pendant ce temps, les jeux peuvent saccader. Ensuite, ils tournent mieux.",
            "After a game or driver update, Steam processes its Vulkan shaders: meanwhile, games may stutter. Afterwards, they run better.",
          )}
        </p>
        {#if precache.restartToSpeedUp}
          <p>
            {t(
              `Steam ne prend que ${precache.threads ?? t("quelques", "a few")} cœurs sur ${precache.cores} : « Accélérer » le relance avec tous, sans repartir de zéro.`,
              `Steam only uses ${precache.threads ?? "a few"} cores out of ${precache.cores}: “Speed up” restarts it with all of them, without starting over.`,
            )}
          </p>
        {/if}
        {#if stalled}
          <p>
            {t(
              "Steam met en pause la compilation pendant un jeu. Elle reprend d'elle-même ; si elle reste figée, fermez Steam et rouvrez-le.",
              "Steam pauses the compilation during a game. It resumes on its own; if it stays frozen, close Steam and open it again.",
            )}
          </p>
        {/if}
        {#if ratio === null && !precache.readable}
          <p>{t("Steam ne donne pas son avancement à Last1 Panel.", "Steam doesn't share its progress with Last1 Panel.")}</p>
        {/if}
        {#if precache.runningSecs !== null || cores !== null}
          <p class="banner__facts">
            {#if precache.runningSecs !== null}{t(`En cours depuis ${since(precache.runningSecs)}`, `Running for ${since(precache.runningSecs)}`)}{/if}
            {#if cores !== null}{t(`${num(cores, 1)} cœurs au travail`, `${num(cores, 1)} cores at work`)}{/if}
          </p>
        {/if}
      </div>
    {/if}
    <Progress {ratio} label={t("Avancement", "Progress")} />
  </section>
{:else if stopped && stopped.ratio !== null && stopped.ratio < 0.95}
  <Callout icon="horloge" title={t(`En pause à ${percent(Math.floor(stopped.ratio * 100))}`, `Paused at ${percent(Math.floor(stopped.ratio * 100))}`)}>
    {t("Steam reprendra plus tard.", "Steam will resume later.")}
  </Callout>
{:else if stopped}
  <Callout kind="success" title={stopped.game ? t(`${stopped.game} est prêt`, `${stopped.game} is ready`) : t("Vos jeux sont prêts", "Your games are ready")} />
{/if}

<style>
  .banner__head {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    min-height: 4rem;
    padding: var(--space-2) var(--space-3) var(--space-2) 1.125rem;
    color: var(--color-heading);
  }

  .banner__text {
    display: grid;
    flex: 1;
    min-width: 0;
  }

  .banner__text strong {
    overflow: hidden;
    font-size: 0.9375rem;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .banner__percent {
    font: var(--weight-display) var(--text-2xl) / 1 var(--font-display);
    font-variant-numeric: tabular-nums;
  }

  .banner__more {
    display: grid;
    gap: var(--space-2);
    max-width: 46rem;
    padding: 0 1.125rem var(--space-4) 3.5rem;
    color: var(--color-text-muted);
  }

  .banner__facts {
    display: flex;
    gap: var(--space-5);
    font-variant-numeric: tabular-nums;
  }
</style>
