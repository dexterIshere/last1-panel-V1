<!-- Performance: how the PC stands in a few words, one button that fixes everything
     (the password is asked once), then one line per thing to fix. Explanations, what's
     already fine and the report are folded. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { GameSession, PerfFix, PerfFixed, PerfNotFixed, PerfReport } from "$lib/api/types";
  import SessionTile from "$lib/components/perf/SessionTile.svelte";
  import SessionDialog from "$lib/components/perf/SessionDialog.svelte";
  import { checkWords, fixWords } from "$lib/components/perf/words";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Fold from "$lib/components/ui/Fold.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Scene from "$lib/components/ui/Scene.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import { locale, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { perfFix } from "$lib/state/perfFix.svelte";
  import { spoken } from "$lib/state/spoken";
  import { arrows } from "$lib/util/arrows";
  import { onMount } from "svelte";

  let report = $state<PerfReport | null>(null);
  let loading = $state(true);
  /** Fixes in progress (one or all), even ones started before switching pages. */
  const fixing = $derived(perfFix.kinds);
  let error = $state<string | null>(null);
  let notices = $state<string[]>([]);
  /** The last click: what's set, and what isn't, with why. */
  let done = $state<PerfFix[]>([]);
  let failed = $state<PerfNotFixed[]>([]);
  let copied = $state(false);
  /** When the PC was last read ("Read again" shows it). */
  let readAt = $state<string | null>(null);
  /** Lines whose explanation is open. */
  let open = $state<Record<string, boolean>>({});
  let shown = $state<GameSession | null>(null);

  async function load() {
    loading = true;
    error = null;
    try {
      report = await api.performanceReport();
      readAt = new Date().toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
    } catch (e) {
      error = errorMessage(e);
    }
    loading = false;
  }

  onMount(() => {
    // came back to the page mid-fix: its result shows up here
    if (perfFix.running) void follow(perfFix.kinds, perfFix.running);
    return spoken((again) => {
      // what the last click did was said once, in the other language
      if (again) {
        notices = [];
        failed = [];
      }
      return load();
    });
  });

  const fix = (kinds: PerfFix[]) => follow(kinds, perfFix.start(kinds));

  async function follow(kinds: PerfFix[], running: Promise<PerfFixed>) {
    error = null;
    notices = [];
    done = [];
    failed = [];
    try {
      const result = await running;
      await load();
      // read again afterwards so a fix that didn't stick says so, never silent
      const stuck = kinds.filter(
        (kind) => kind !== "restart" && !result.failed.some((f) => f.fix === kind) && report?.checks.some((c) => c.fix === kind),
      );
      const reason = t(
        "Pas pris effet. Le rapport de ce PC (« Copier le rapport ») dit pourquoi.",
        "Did not take effect. This PC's report (“Copy the report”) says why.",
      );
      failed = [...result.failed, ...stuck.map((fix) => ({ fix, reason }))];
      done = kinds.filter((kind) => !failed.some((f) => f.fix === kind));
      if (stuck.length === 0) notices = result.notices;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function copy() {
    if (!report) return;
    await navigator.clipboard.writeText(report.text).catch(() => undefined);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  // Steam's shader compiling has its own live line (ShaderBanner): the report's is
  // frozen at read time
  const RANK = { problem: 0, warning: 1, info: 2, ok: 3 };
  const checks = $derived((report?.checks ?? []).filter((c) => c.id !== "shader-precache").toSorted((a, b) => RANK[a.level] - RANK[b.level]));
  /** Everything the player can act on, the worst first: one color, one list. */
  const lines = $derived(checks.filter((c) => c.level !== "ok" && (c.level !== "info" || c.fix !== null)));
  /** Nothing to do about these: folded with what's in place. */
  const known = $derived(checks.filter((c) => !lines.includes(c)));
  /** Everything fixable in one click (restart stays separate), once each: two checks can
   * offer the same fix. */
  const fixable = $derived([...new Set(checks.flatMap((c) => (c.fix && c.fix !== "restart" ? [c.fix] : [])))]);
  const fixingAll = $derived(fixing.length > 1 || (fixing.length === 1 && fixable.length === 1 && fixing[0] === fixable[0]));

  let confirmRestart = $state(false);
  // full update: say what it touches first (packages, desktop, kernel, driver)
  let confirmUpdate = $state<string | null>(null);
  /** Fixes to run once the update is accepted. */
  let afterUpdate: PerfFix[] = [];

  /** One fix, or all of them: a restart and a whole system update ask first. */
  function start(kinds: PerfFix[]) {
    const update = kinds.includes("system-update") ? report?.checks.find((c) => c.fix === "system-update") : undefined;
    if (kinds.includes("restart")) confirmRestart = true;
    else if (update) {
      afterUpdate = kinds;
      confirmUpdate = update.detail;
    } else void fix(kinds);
  }

  const sentence = (kind: PerfFix) => {
    const check = report?.checks.find((c) => c.fix === kind);
    return fixWords(kind).title ?? check?.title ?? fixWords(kind).button;
  };

  const hero = $derived(
    lines.length === 0
      ? { title: t("Prêt à jouer", "Ready to play"), words: t("Rien ne freine vos jeux.", "Nothing holds your games back."), scene: "ready" as const }
      : {
          title:
            fixable.length > 0
              ? lines.length > 1
                ? t(`${lines.length} choses à régler`, `${lines.length} things to fix`)
                : t("Une chose à régler", "One thing to fix")
              : lines.length > 1
                ? t(`${lines.length} choses à voir`, `${lines.length} things to see`)
                : t("Une chose à voir", "One thing to see"),
          words: t("Vos jeux peuvent aller plus vite.", "Your games can go faster."),
          scene: "todo" as const,
        },
  );
  const card = $derived(app.gamesGpu?.name ?? "");
</script>

{#if report}
  <header class="hero">
    <div class="hero__text">
      <h1 class="display-title">{hero.title}</h1>
      <p>{hero.words}</p>
      <div class="hero__actions">
        {#if fixable.length > 0}
          <button class="btn btn--primary btn--lg" onclick={() => start(fixable)} disabled={fixing.length > 0}>
            {#if fixingAll}<Spinner />{t("Réglage…", "Fixing…")}{:else}{t("Tout régler", "Fix everything")}{/if}
          </button>
        {/if}
        <button class="btn btn--ghost btn--lg" onclick={load} disabled={loading} title={readAt ? t(`Lu à ${readAt}`, `Read at ${readAt}`) : undefined}>
          {#if loading}<Spinner />{:else}<Icon name="relancer" size={20} />{/if}{t("Relire", "Read again")}
        </button>
      </div>
    </div>
    <Scene name={hero.scene} />
  </header>
{:else}
  <header class="hero">
    <div class="hero__text">
      <h1 class="display-title">{t("Performances", "Performance")}</h1>
      {#if loading}<p class="reading"><Spinner />{t("Lecture du PC…", "Reading the PC…")}</p>{/if}
    </div>
  </header>
{/if}

{#if error}
  <Callout kind="danger" title={t("Ça n'a pas marché", "That didn't work")} onclose={() => (error = null)}>
    {error}
    {#snippet actions()}{#if !report}<button class="btn" onclick={load}>{t("Réessayer", "Try again")}</button>{/if}{/snippet}
  </Callout>
{/if}
{#if failed.length > 0}
  <Callout kind="danger" title={done.length > 0 ? t("Tout n'est pas réglé", "Not everything is fixed") : t("Pas réglé", "Not fixed")} onclose={() => (failed = [])}>
    <ul class="failed">
      {#each failed as { fix, reason } (fix)}<li><strong>{sentence(fix)}</strong> {reason}</li>{/each}
    </ul>
  </Callout>
{/if}
{#if done.length > 0 && !loading}
  <Callout kind="success" title={done.length > 1 ? t(`${done.length} choses réglées`, `${done.length} things fixed`) : t("C'est réglé", "Fixed")} onclose={() => (done = [])}>
    {notices.join(" ")}
  </Callout>
{/if}

{#if report}
  {#if lines.length > 0}
    <ul class="lines" use:arrows={".line__open"}>
      <!-- index in the key: two cards can give two lines with the same id -->
      {#each lines as check, i (`${check.id}:${i}`)}
        {@const words = checkWords(check)}
        {@const key = `${check.id}:${i}`}
        <li class="line tile">
          <div class="line__row">
            <button class="tile line__open" aria-expanded={open[key] ?? false} onclick={() => (open[key] = !open[key])}>
              <span class="line__icon"><Icon name={words.icon} /></span>
              <span class="line__title">{words.title}</span>
              <Icon name="chevron" size={18} turned={open[key]} />
            </button>
            {#if check.fix}
              <button class="btn line__fix" onclick={() => start([check.fix!])} disabled={fixing.length > 0}>
                {#if fixing.includes(check.fix)}<Spinner />{/if}{words.button}
              </button>
            {/if}
          </div>
          {#if open[key]}
            <div class="line__more">
              {#if words.title !== check.title}<strong>{check.title}</strong>{/if}
              <p>{check.detail}</p>
            </div>
          {/if}
        </li>
      {/each}
    </ul>
  {/if}

  {#if report.sessions.length > 0}
    <section class="sessions">
      <h2 class="block-title">{t("Dernières parties", "Last games")}</h2>
      <div class="sessions__grid" use:arrows>
        {#each report.sessions as session (session.program + session.started)}
          <SessionTile {session} onopen={() => (shown = session)} />
        {/each}
      </div>
    </section>
  {/if}

  <div class="folds">
    {#if known.length > 0}
      <Fold icon="coche" title={t("Déjà vérifié", "Already checked")} words={t(`${known.length} points`, `${known.length} points`)}>
        <ul class="known">
          {#each known as check, i (`${check.id}:${i}`)}
            <li>
              <span class="known__icon" class:known__icon--ok={check.level === "ok"}><Icon name={check.level === "ok" ? "coche" : "info"} size={18} /></span>
              <span><strong>{check.title}</strong> {check.detail}</span>
            </li>
          {/each}
        </ul>
      </Fold>
    {/if}
    <Fold icon="processeur" title={t("Ce PC", "This PC")} words={card}>
      <dl>
        <dt>{t("Bureau", "Desktop")}</dt>
        <dd>{app.desktop}</dd>
        {#each report.facts as [name, value], i (`${name}:${i}`)}
          <dt>{name}</dt>
          <dd>{value}</dd>
        {/each}
        <dt>Last1 Panel</dt>
        <dd>{app.system?.version}</dd>
      </dl>
      <div class="report">
        <p class="muted">
          {t(
            "Pour de l'aide : ce rapport, le nom du jeu, et ses images par seconde sous Windows et sous Linux.",
            "For help: this report, the game's name, and its frame rate on Windows and on Linux.",
          )}
        </p>
        <button class="btn" onclick={copy}>
          <Icon name={copied ? "coche" : "copier"} size={18} />{copied ? t("Copié", "Copied") : t("Copier le rapport", "Copy the report")}
        </button>
      </div>
    </Fold>
  </div>
{/if}

{#if shown}
  <SessionDialog session={shown} onclose={() => (shown = null)} />
{/if}

{#if confirmRestart}
  <WarningDialog
    icon="redemarrer"
    danger={false}
    title={t("Redémarrer le PC ?", "Restart the PC?")}
    confirmLabel={t("Redémarrer", "Restart")}
    onconfirm={() => {
      confirmRestart = false;
      void fix(["restart"]);
    }}
    oncancel={() => (confirmRestart = false)}
  >
    <p>{t("Les programmes ouverts seront fermés : enregistrez votre travail avant.", "Open programs will be closed: save your work first.")}</p>
  </WarningDialog>
{/if}

{#if confirmUpdate}
  <WarningDialog
    icon="maj"
    danger={false}
    title={t("Mettre à jour tout le système ?", "Update the whole system?")}
    confirmLabel={t("Mettre à jour", "Update")}
    onconfirm={() => {
      confirmUpdate = null;
      void fix(afterUpdate);
    }}
    oncancel={() => (confirmUpdate = null)}
  >
    <p>{confirmUpdate}</p>
    <p>
      {t(
        "Last1 Panel vérifie avant que rien ne cassera le bureau, et s'arrête sinon. Comptez quelques minutes, puis redémarrez le PC.",
        "Last1 Panel checks first that nothing will break the desktop, and stops otherwise. Allow a few minutes, then restart the PC.",
      )}
    </p>
  </WarningDialog>
{/if}

<style>
  .hero {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 2rem;
  }

  .hero__text {
    display: grid;
    gap: var(--space-4);
  }

  .hero h1 {
    max-width: 11em;
    font-size: clamp(2.5rem, 4.6vw, 3.5rem);
  }

  .hero p {
    font-size: var(--text-lg);
  }

  .hero__actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }

  .reading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    color: var(--color-text-muted);
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .failed {
    display: grid;
    gap: var(--space-1);
    /* reasons can be copied */
    user-select: text;
  }

  .lines,
  .folds {
    display: grid;
    gap: var(--space-2);
  }

  .line__row {
    display: flex;
    align-items: center;
    padding-right: var(--space-3);
  }

  .line__open {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 0.875rem;
    min-width: 0;
    min-height: 4rem;
    padding: var(--space-2) 1.125rem;
    color: var(--color-text-muted);
  }

  .line__icon {
    line-height: 0;
    color: var(--color-warning);
  }

  .line__title {
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .line__fix {
    min-width: 7rem;
  }

  .line__more {
    display: grid;
    gap: var(--space-1);
    max-width: 48rem;
    padding: 0 1.125rem 1.125rem 3.5rem;
    color: var(--color-text-muted);
    /* commands to run can be selected and copied */
    user-select: text;
  }

  .line__more strong {
    color: var(--color-text);
  }

  .sessions {
    display: grid;
    gap: var(--space-3);
  }

  .sessions__grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(20rem, 1fr));
    gap: var(--space-3);
  }

  .known {
    display: grid;
    gap: var(--space-3);
    color: var(--color-text-muted);
    user-select: text;
  }

  .known li {
    display: flex;
    gap: var(--space-3);
  }

  .known strong {
    margin-right: var(--space-1);
    color: var(--color-heading);
    font-weight: 600;
  }

  .known__icon {
    line-height: 0;
    padding-top: 2px;
  }

  .known__icon--ok {
    color: var(--color-volt);
  }

  dl {
    display: grid;
    grid-template-columns: minmax(9rem, auto) 1fr;
    gap: var(--space-2) var(--space-5);
    margin: 0;
    user-select: text;
  }

  dt {
    color: var(--color-text-muted);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
    color: var(--color-heading);
  }

  .report {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }
</style>
