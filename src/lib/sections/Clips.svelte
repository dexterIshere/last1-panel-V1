<!-- Clips: like Medal, F8 saves the last minute of the current game, F9 starts or stops
     a recording. The videos as pictures: a click watches one, deleting asks first. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { Clip, ClipsState } from "$lib/api/types";
  import { gameOfClip } from "$lib/clips";
  import ClipTile from "$lib/components/clips/ClipTile.svelte";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Scene from "$lib/components/ui/Scene.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import { t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { spoken } from "$lib/state/spoken";
  import { arrows } from "$lib/util/arrows";
  import { confirmed } from "$lib/util/confirm";
  import { repeat } from "$lib/util/timer";
  import { onMount, tick } from "svelte";

  let info = $state<ClipsState | null>(null);
  let error = $state<string | null>(null);
  let installing = $state(false);
  /** Turning clips on or off: what's read meanwhile doesn't move the switch back. */
  let switching = false;
  /** Video to delete, once the player says yes. */
  let deleting = $state<Clip | null>(null);
  let grid = $state<HTMLElement | null>(null);

  async function load() {
    try {
      const next = await api.clipsState();
      if (switching && info) next.enabled = info.enabled;
      info = next;
    } catch (e) {
      // a read that fails while the page already shows something: the next one will do
      if (!info) error = errorMessage(e);
    }
  }

  // a clip saved while the page is open shows up. Nothing behind a game: it's all read
  // again when the window comes back
  onMount(() => {
    const quiet = repeat(load, { active: 5_000, behind: 0 });
    const still = spoken((again) => {
      if (!again) return;
      error = null;
      return load();
    });
    return () => {
      quiet();
      still();
    };
  });

  async function act(work: () => Promise<void>): Promise<boolean> {
    error = null;
    try {
      await work();
      return true;
    } catch (e) {
      error = errorMessage(e);
      return false;
    }
  }

  async function install() {
    installing = true;
    if (await act(() => api.installClips())) await load();
    installing = false;
  }

  async function turn(enabled: boolean) {
    if (!info || switching) return;
    switching = true;
    info.enabled = enabled;
    if (!(await act(() => api.setClips(enabled)))) info.enabled = !enabled;
    switching = false;
  }

  async function remove(clip: Clip) {
    const at = info?.clips.findIndex((c) => c.path === clip.path) ?? -1;
    await act(() => api.deleteClip(clip.path));
    await load();
    await tick();
    // the focus stays where the video was
    const tiles = grid?.querySelectorAll<HTMLElement>("[data-tile]");
    tiles?.[Math.min(at, tiles.length - 1)]?.focus();
  }

  const deletion = confirmed<Clip>((clip) => (deleting = clip), remove);

  const folder = () => act(() => api.openClip(info!.folder));
</script>

<PageHead title={t("Vos clips", "Your clips")}>
  {#if info}
    <button class="btn" onclick={folder} title={info.folder}><Icon name="dossier" size={18} />{t("Ouvrir le dossier", "Open the folder")}</button>
  {/if}
</PageHead>

{#if error}<Callout kind="danger" title={t("Ça n'a pas marché", "That didn't work")} onclose={() => (error = null)}>{error}</Callout>{/if}

{#snippet keys()}
  <span class="keys">
    <span><kbd>F8</kbd>{t("garde la dernière minute", "keeps the last minute")}</span>
    <span><kbd>F9</kbd>{t("filme la partie", "records the game")}</span>
  </span>
{/snippet}

{#if !info}
  {#if !error}<p class="muted loading"><Spinner />{t("Lecture de vos clips…", "Reading your clips…")}</p>{/if}
{:else}
  {#if info.vice}
    <Callout icon="clips" title={t("Vice fait vos clips", "Vice makes your clips")}>
      {t("Last1 Panel n'enregistre rien, pour ne pas le gêner.", "Last1 Panel records nothing, so as not to get in its way.")}
      {#snippet actions()}<button class="btn btn--primary" onclick={() => act(() => api.openVice())}>{t("Ouvrir Vice", "Open Vice")}</button>{/snippet}
    </Callout>
  {:else if !info.installed}
    <section class="start tile">
      <div>
        <h2>{t("Gardez vos meilleurs moments", "Keep your best moments")}</h2>
        {@render keys()}
        {#if app.system?.tools.pacman === false}
          <p>{t("Installez gpu-screen-recorder depuis votre système, puis revenez ici.", "Install gpu-screen-recorder from your system, then come back here.")}</p>
        {:else}
          <button class="btn btn--primary btn--lg" onclick={install} disabled={installing}>
            {#if installing}<Spinner />{t("Installation…", "Installing…")}{:else}{t("Activer les clips", "Turn on clips")}{/if}
          </button>
        {/if}
      </div>
      <Scene name="clips" />
    </section>
  {:else}
    <section class="power tile">
      <Icon name="clips" />
      <div>
        <strong>{t("Clips pendant les jeux", "Clips during games")}</strong>
        {@render keys()}
      </div>
      <button class="switch" role="switch" aria-checked={info.enabled} aria-label={t("Clips pendant les jeux", "Clips during games")} onclick={() => turn(!info!.enabled)}></button>
    </section>
    {#if !info.hotkeys}
      <Callout kind="warning" title={t("Ce bureau ne transmet pas F8 et F9", "This desktop doesn't pass on F8 and F9")}>
        {t("Ils marchent sur Hyprland et KDE Plasma.", "They work on Hyprland and KDE Plasma.")}
      </Callout>
    {/if}
  {/if}

  {#if info.clips.length > 0}
    <ul class="grid" bind:this={grid} use:arrows>
      {#each info.clips as clip (clip.path)}
        <ClipTile {clip} onwatch={() => act(() => api.openClip(clip.path))} onfolder={folder} ondelete={() => deletion.ask(clip)} />
      {/each}
    </ul>
  {:else if info.installed && !info.vice}
    <div class="empty">
      <Scene name="clips" />
      <p>{t("Pendant un jeu, appuyez sur F8 : la vidéo arrive ici.", "During a game, press F8: the video shows up here.")}</p>
    </div>
  {/if}
{/if}

{#if deleting}
  <WarningDialog
    icon="poubelle"
    title={t("Supprimer cette vidéo ?", "Delete this video?")}
    confirmLabel={t("Supprimer", "Delete")}
    oncancel={deletion.no}
    onconfirm={deletion.yes}
  >
    <p><strong>{gameOfClip(deleting.name) || deleting.name}</strong></p>
    <p>{t("Elle ne passe pas par la corbeille : c'est pour de bon.", "It doesn't go to the trash: it's for good.")}</p>
  </WarningDialog>
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .power {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    min-height: 4rem;
    padding: var(--space-3) 1.125rem;
    color: var(--color-heading);
  }

  .power div {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) 1.625rem;
  }

  .power strong {
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .keys {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-5);
    color: var(--color-text-muted);
  }

  .keys > span {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }

  kbd {
    padding: 0.125rem 0.5rem;
    background: var(--color-border);
    color: var(--color-heading);
    font: 700 var(--text-sm) / 1.5 var(--font-mono);
  }

  .start {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 2rem;
    padding: 2rem;
  }

  .start div {
    display: grid;
    justify-items: start;
    gap: var(--space-5);
  }

  .start h2 {
    max-width: 14em;
    font-size: var(--text-2xl);
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(16.5rem, 1fr));
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .empty {
    display: grid;
    flex: 1;
    align-content: center;
    justify-items: center;
    gap: var(--space-5);
    min-height: 18rem;
    color: var(--color-heading);
    font-size: var(--text-lg);
  }
</style>
