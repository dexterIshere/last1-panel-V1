<!-- Performance: what's holding games back on this PC, and a button for each
     fixable item ("Fix everything" asks for the password once). -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { PerfCheck, PerfFix, PerfReport } from "$lib/api/types";
  import SectionHeader from "$lib/components/layout/SectionHeader.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import FpsChart from "$lib/components/FpsChart.svelte";
  import Segmented from "$lib/components/ui/Segmented.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import Switch from "$lib/components/ui/Switch.svelte";
  import { app } from "$lib/state/app.svelte";
  import { perfFix } from "$lib/state/perfFix.svelte";
  import { onMount } from "svelte";
  import { i18n, t } from "$lib/i18n.svelte";
  import { Check, CircleAlert, Copy, Info, RefreshCw, TriangleAlert, Wrench } from "@lucide/svelte";

  let report = $state<PerfReport | null>(null);
  let loading = $state(true);
  /** Fixes in progress (one or all), even ones started before switching pages. */
  const fixing = $derived(perfFix.kinds);
  let error = $state<string | null>(null);
  let notices = $state<string[]>([]);
  let copied = $state(false);
  /** Sessions as a table, or one session as a chart. */
  let view = $state<"table" | "chart">("table");
  let charted = $state(0);

  /** When the PC was last read ("Run again" shows it). */
  let readAt = $state<string | null>(null);

  async function load() {
    loading = true;
    error = null;
    try {
      report = await api.performanceReport();
      readAt = new Date().toLocaleTimeString(i18n.lang === "fr" ? "fr-FR" : "en-GB", { hour: "2-digit", minute: "2-digit", second: "2-digit" });
    } catch (e) {
      error = errorMessage(e);
    }
    loading = false;
  }

  $effect(() => {
    load();
  });

  const sharing = $derived(app.sharing);
  const setSharing = (enabled: boolean) => app.setSharing(enabled).catch((e) => (error = errorMessage(e)));

  const fix = (kinds: PerfFix[]) => follow(kinds, perfFix.start(kinds));

  // came back to the page mid-fix, its result shows up here
  onMount(() => {
    if (perfFix.running) follow(perfFix.kinds, perfFix.running);
  });

  async function follow(kinds: PerfFix[], running: Promise<string[]>) {
    error = null;
    notices = [];
    try {
      notices = await running;
      await load();
      // read again afterwards so a fix that didn't stick says so, never silent
      const stuck = kinds.filter((kind) => kind !== "restart" && report?.checks.some((c) => c.fix === kind));
      if (stuck.length > 0) {
        notices = [];
        error = t(
          `Pas pris effet : ${stuck.map(fixLabel).join(", ")}. Le rapport de ce PC (« Copier le rapport ») dit pourquoi.`,
          `Did not take effect: ${stuck.map(fixLabel).join(", ")}. This PC's report (“Copy the report”) says why.`,
        );
      }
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

  /** Steam shader compiling has its own live banner (ShaderBanner), so skip the
   * report line, it's frozen at read time. */
  const checks = $derived(report?.checks.filter((c) => c.id !== "shader-precache") ?? []);
  const toFix = $derived(checks.filter((c) => c.level === "problem" || c.level === "warning").length);
  /** Everything fixable in one click (restart stays separate). */
  const fixable = $derived(report?.checks.flatMap((c) => (c.fix && c.fix !== "restart" ? [c.fix] : [])) ?? []);
  let confirmRestart = $state(false);
  // full update: say what it touches first (packages, desktop, kernel, driver)
  let confirmUpdate = $state<string | null>(null);
  /** Fixes to run once the update is accepted ("Fix everything"). */
  let afterUpdate = $state<PerfFix[]>(["system-update"]);
  function fixAll() {
    const update = report?.checks.find((c) => c.fix === "system-update");
    if (update) {
      afterUpdate = fixable;
      confirmUpdate = update.detail;
    } else {
      fix(fixable);
    }
  }
  const fixLabel = (kind: PerfFix) =>
    ({
      "low-latency": t("Rendre la latence aux jeux", "Give latency back to games"),
      "install-mango-hud": t("Installer MangoHud", "Install MangoHud"),
      "wrap-games": t("Activer pour tous les jeux", "Turn on for all games"),
      performance: t("Pleine vitesse", "Full speed"),
      ntsync: t("Activer NTSync", "Turn on NTSync"),
      "shader-cache": t("Agrandir à 12 Go", "Enlarge to 12 GB"),
      "split-lock": t("Arrêter ce frein", "Stop this slowdown"),
      "x3d-cache": t("Mettre les jeux sur la 3D V-Cache", "Put games on the 3D V-Cache"),
      scheduler: t("Revenir à l'ordonnanceur du noyau", "Go back to the kernel's scheduler"),
      zram: t("Garder la mémoire hors du disque", "Keep memory off the disk"),
      restart: t("Redémarrer le PC", "Restart the PC"),
      "vulkan-driver": t("Installer le pilote Vulkan", "Install the Vulkan driver"),
      "system-update": t("Mettre à jour le système", "Update the system"),
      "hyprland-lua": t("Reprendre ma configuration", "Restore my configuration"),
      "game-mode": t("Faire passer le jeu en premier", "Put the game first"),
      "panel-self-refresh": t("Couper le Panel Self Refresh", "Turn off Panel Self Refresh"),
      "cpu-power-limit": t("Libérer le processeur", "Unlock the CPU"),
      "gpu-power-max": t("Libérer la carte", "Unlock the card"),
      "razer-cooling": t("Refroidir en jeu", "Cool down in games"),
      "game-textures": t("Baisser les textures d'un cran", "Lower textures one step"),
    })[kind];
  const icon = (check: PerfCheck) => ({ problem: CircleAlert, warning: TriangleAlert, info: Info, ok: Check })[check.level];
</script>

<SectionHeader
  title={t("Performances en jeu", "In-game performance")}
  lead={t(
    "Ce qui fait perdre des images par seconde sur ce PC par rapport à Windows, et le bouton qui le règle. Le mot de passe du PC est demandé une fois.",
    "What costs frames per second on this PC compared to Windows, and the button that fixes it. The PC's password is asked once.",
  )}
>
  {#snippet actions()}
    {#if fixable.length > 0}
      <button class="btn btn--primary" onclick={fixAll} disabled={fixing.length > 0}>
        {#if fixing.length > 0 && fixing.length === fixable.length}<Spinner />{:else}<Wrench size={16} />{/if}{t(`Tout régler (${fixable.length})`, `Fix everything (${fixable.length})`)}
      </button>
    {/if}
    <button class="btn" onclick={copy} disabled={!report}>
      {#if copied}<Check size={16} />{:else}<Copy size={16} />{/if}{t("Copier le rapport", "Copy the report")}
    </button>
    <button class="btn" onclick={load} disabled={loading}>
      {#if loading}<Spinner />{:else}<RefreshCw size={16} />{/if}{t("Relancer", "Run again")}
    </button>
    {#if readAt && !loading}<span class="read-at muted">{t(`Lu à ${readAt}`, `Read at ${readAt}`)}</span>{/if}
  {/snippet}
</SectionHeader>

{#if error}<Callout kind="danger">{error}</Callout>{/if}
{#each notices as notice (notice)}<Callout kind="info">{notice}</Callout>{/each}

{#if report}
  {#if toFix === 0}
    <Callout kind="success">{t("Rien ne freine les jeux sur ce PC.", "Nothing holds games back on this PC.")}</Callout>
  {/if}
  <div class="layout">
    <section class="panel card">
      <ul class="checks">
        <!-- index in the key, two GPUs can give two rows with the same id -->
        {#each checks as check, i (`${check.id}:${i}`)}
          {@const Icon = icon(check)}
          <li class="check check--{check.level}">
            <span class="check__icon"><Icon size={18} /></span>
            <div class="check__text">
              <strong>{check.title}</strong>
              <span class="field__hint">{check.detail}</span>
            </div>
            {#if check.fix}
              <button
                class="btn"
                onclick={() =>
                  check.fix === "restart"
                    ? (confirmRestart = true)
                    : check.fix === "system-update"
                      ? ((afterUpdate = ["system-update"]), (confirmUpdate = check.detail))
                      : fix([check.fix!])}
                disabled={fixing.length > 0}
              >
                {#if fixing.includes(check.fix)}<Spinner />{/if}{fixLabel(check.fix)}
              </button>
            {/if}
          </li>
        {/each}
      </ul>
    </section>

    {#if report.sessions.length > 0}
      <section class="panel card sessions">
        <div class="sessions__head">
          <h2>{t("Dernières parties", "Last games")}</h2>
          <Segmented
            label={t("Affichage des parties", "Games view")}
            options={[
              { value: "table", label: t("Tableau", "Table") },
              { value: "chart", label: t("Courbe", "Chart") },
            ]}
            bind:value={view}
          />
        </div>
        {#if view === "chart"}
          {@const session = report.sessions[charted] ?? report.sessions[0]}
          <select class="sessions__pick" value={charted} onchange={(e) => (charted = Number(e.currentTarget.value))}>
            {#each report.sessions as s, i (s.program + s.started)}
              <option value={i}>{s.program} · {s.started} · {s.minutes} min · {s.generatedFrames ? "?" : s.fpsAverage} {t("images/s", "FPS")}</option>
            {/each}
          </select>
          {#if session.timeline.length > 1}
            <FpsChart points={session.timeline} />
          {:else}
            <p class="field__hint">{t("Pas de relevé au fil du temps pour cette partie.", "No over-time record for this game.")}</p>
          {/if}
          {#if session.details.length > 0}
            <ul class="chips">
              {#each session.details as detail, i (i)}<li>{detail}</li>{/each}
            </ul>
          {/if}
        {:else}
        <table>
          <thead>
            <tr>
              <th>{t("Jeu", "Game")}</th>
              <th>{t("Images/s", "FPS")}</th>
              <th>1 %</th>
              <th>{t("Processeur", "CPU")}</th>
              <th>{t("Carte", "GPU")}</th>
              <th>{t("Limite", "Limit")}</th>
            </tr>
          </thead>
          <tbody>
            {#each report.sessions as session (session.program + session.started)}
              <tr>
                <td><strong>{session.program}</strong><span class="field__hint">{session.started} · {session.minutes} min</span></td>
                <td class="mono">{session.generatedFrames ? "?" : session.fpsAverage}</td>
                <td class="mono">{session.fpsOnePercentLow}</td>
                <td class="mono">{session.cpuLoad} %</td>
                <td class="mono">{session.gpuLoad} %</td>
                <td>{session.limit === "gpu" ? t("Carte graphique", "Graphics card") : session.limit === "cpu" ? t("Processeur", "CPU") : session.limit === "cap" ? t("Plafond d'images (synchro, limite)", "Frame cap (sync, limit)") : session.limit === "loading" ? t("Non mesurée (chargement, jeu en arrière-plan)", "Not measured (loading, game in the background)") : "?"}</td>
              </tr>
              {#if session.details.length > 0}
                <tr class="details">
                  <td colspan="6">
                    <ul class="chips">
                      {#each session.details as detail, i (i)}<li>{detail}</li>{/each}
                    </ul>
                  </td>
                </tr>
              {/if}
            {/each}
          </tbody>
        </table>
        {/if}
      </section>
    {/if}

    <aside class="panel card facts">
      <h2>{t("Ce PC", "This PC")}</h2>
      <dl>
        {#each report.facts as [name, value], i (`${name}:${i}`)}
          <dt>{name}</dt>
          <dd class="mono">{value}</dd>
        {/each}
      </dl>
      <p class="field__hint">
        {t(
          "Pour de l'aide : « Copier le rapport », avec le nom du jeu et les images par seconde sous Windows et sous Linux.",
          "For help: “Copy the report”, with the game's name and the frame rate on Windows and on Linux.",
        )}
      </p>
      {#if sharing && !sharing.tester}
        <Switch
          label={t("Partager ces rapports", "Share these reports")}
          hint={t(
            sharing.goToLinux
              ? "Avec last1.fun, après chacune de vos parties, pour optimiser go-to-linux et Last1 Panel : composants, diagnostic, images par seconde. Rattachés à votre compte last1.fun."
              : "Avec last1.fun, après chacune de vos parties, pour optimiser Last1 Panel : composants, diagnostic, images par seconde. Ni nom ni compte.",
            sharing.goToLinux
              ? "With last1.fun, after each of your games, to optimize go-to-linux and Last1 Panel: components, diagnostic, frame rate. Linked to your last1.fun account."
              : "With last1.fun, after each of your games, to optimize Last1 Panel: components, diagnostic, frame rate. No name, no account.",
          )}
          checked={sharing.enabled}
          onchange={setSharing}
        />
      {/if}
    </aside>
  </div>
{:else if loading}
  <p class="muted"><Spinner /> {t("Lecture du PC…", "Reading the PC…")}</p>
{/if}

{#if confirmRestart}
  <WarningDialog
    title={t("Redémarrer le PC ?", "Restart the PC?")}
    confirmLabel={t("Redémarrer", "Restart")}
    onconfirm={() => {
      confirmRestart = false;
      fix(["restart"]);
    }}
    oncancel={() => (confirmRestart = false)}
  >
    <p>{t("Les programmes ouverts seront fermés : enregistrez votre travail avant.", "Open programs will be closed: save your work first.")}</p>
  </WarningDialog>
{/if}

{#if confirmUpdate}
  <WarningDialog
    title={t("Mettre à jour tout le système ?", "Update the whole system?")}
    confirmLabel={t("Mettre à jour", "Update")}
    onconfirm={() => {
      confirmUpdate = null;
      fix(afterUpdate);
    }}
    oncancel={() => {
      confirmUpdate = null;
      afterUpdate = ["system-update"];
    }}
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
  .read-at {
    align-self: center;
    font-size: var(--text-sm);
  }

  .layout {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 20rem;
    gap: var(--space-4);
    align-items: start;
  }

  .card {
    padding: var(--space-4);
  }

  .checks {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .check {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-3);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
  }

  .check__icon {
    display: grid;
    place-items: center;
    flex: none;
  }

  .check--problem {
    border-color: var(--color-danger-line);
  }

  .check--problem .check__icon {
    color: var(--color-danger);
  }

  .check--warning {
    border-color: var(--color-warning-line);
  }

  .check--warning .check__icon {
    color: var(--color-warning);
  }

  .check--info .check__icon {
    color: var(--color-text-muted);
  }

  .check--ok .check__icon {
    color: var(--color-volt);
  }

  .check__text {
    display: grid;
    flex: 1;
    gap: 2px;
    min-width: 0;
    /* commands to run can be selected and copied */
    user-select: text;
  }

  .sessions {
    grid-column: 1;
    overflow-x: auto;
  }

  table {
    width: 100%;
    margin-top: var(--space-3);
    border-collapse: collapse;
    font-size: var(--text-sm);
  }

  th,
  td {
    padding: var(--space-2);
    border-bottom: 1px solid var(--color-border);
    text-align: left;
    vertical-align: top;
  }

  td strong {
    display: block;
  }

  /* session context, under its row */
  tr:has(+ .details) td {
    border-bottom: 0;
  }

  .details td {
    padding-top: 0;
  }

  .sessions__head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .sessions__pick {
    margin-top: var(--space-3);
    max-width: 100%;
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1);
    margin: var(--space-2) 0 0;
    padding: 0;
    list-style: none;
  }

  .details .chips {
    margin: 0;
  }

  .chips li {
    padding: 1px var(--space-2);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
    color: var(--color-text-muted);
    font-size: var(--text-xs);
  }

  th {
    color: var(--color-text-muted);
    font-weight: 600;
  }

  .facts {
    grid-row: 1 / span 2;
    grid-column: 2;
    display: grid;
    gap: var(--space-3);
  }

  h2 {
    font-size: var(--text-lg);
  }

  dl {
    display: grid;
    gap: var(--space-1);
    margin: 0;
  }

  dt {
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  dd {
    margin: 0 0 var(--space-2);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }

  @media (max-width: 70rem) {
    .layout {
      grid-template-columns: minmax(0, 1fr);
    }

    .facts {
      grid-row: auto;
      grid-column: auto;
    }
  }
</style>
