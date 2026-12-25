<!-- Games: the library as covers. A click opens a game (GamePage.svelte), "All games"
     comes first. Every change is saved on the spot, used at the game's next launch. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { GameProfile, GamesInfo, GamesSettings, Output } from "$lib/api/types";
  import Cover from "$lib/components/Cover.svelte";
  import GamePage from "$lib/components/games/GamePage.svelte";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import SearchField from "$lib/components/ui/SearchField.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { summary } from "$lib/components/games/summary";
  import { EMPTY, withChange } from "$lib/games";
  import { t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { spoken } from "$lib/state/spoken";
  import { arrows } from "$lib/util/arrows";
  import { find } from "$lib/util/find";
  import { latest } from "$lib/util/latest";
  import { onMount, tick } from "svelte";

  let info = $state<GamesInfo | null>(null);
  /** Settings as they are on disk: back to them if a save fails. */
  let onDisk: GamesSettings;
  /** Screens: HDR and G-SYNC/FreeSync of the games depend on them. */
  let screens = $state<Output[]>([]);
  let query = $state("");
  /** Turning Last1 Panel on or off for games (Steam may close and reopen). */
  let wrapping = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let saved = $state(false);
  let grid = $state<HTMLElement | null>(null);

  const found = $derived(find(info?.games ?? [], query, (g) => g.name));
  /** What's set for every game, in a few words. */
  const common = $derived(info ? summary(info.settings.global, info.colorProfiles) : []);
  /** Games whose launch doesn't go through Last1 Panel yet. */
  const waiting = $derived(info?.games.filter((g) => !g.wrapped) ?? []);
  const game = $derived(info?.games.find((g) => g.appId === app.game) ?? null);

  async function read() {
    const fresh = await api.games();
    fresh.settings.global = { ...EMPTY, ...fresh.settings.global };
    onDisk = structuredClone(fresh.settings);
    info = fresh;
  }

  onMount(() => {
    api.outputs().then((list) => (screens = list), () => undefined);
    return spoken((again) => {
      error = notice = null;
      // the games say nothing: no need to read them again under a change being saved
      if (!again || !info) return read().catch((e) => (error = errorMessage(e)));
    });
  });

  const saver = latest<GamesSettings>(
    async (settings) => {
      await api.saveGameSettings(settings);
      onDisk = settings;
      saved = true;
    },
    0,
    (e) => {
      error = errorMessage(e);
      saved = false;
      if (info) info.settings = structuredClone(onDisk);
    },
  );

  function edit<K extends keyof GameProfile>(key: K, value: GameProfile[K]) {
    if (!info || app.game === null) return;
    error = null;
    info.settings = withChange($state.snapshot(info.settings), app.game, key, value);
    saver.push($state.snapshot(info.settings));
  }

  /** Adds or removes the launch option. If Steam's open it's closed then reopened. */
  async function setWrapped(ids: number[], wrapped: boolean) {
    const steamWasOpen = info?.steamRunning ?? false;
    wrapping = true;
    error = null;
    notice = null;
    try {
      const count = await api.setWrapped(ids, wrapped);
      const fresh = await api.games();
      if (info) {
        info.games = fresh.games;
        info.steamRunning = fresh.steamRunning;
      }
      const done = wrapped
        ? count > 1
          ? t(`Vos réglages sont actifs sur ${count} jeux de plus`, `Your settings are now on for ${count} more games`)
          : t("Vos réglages sont actifs", "Your settings are on")
        : t("Le jeu se lance de nouveau sans vos réglages", "The game launches without your settings again");
      notice = steamWasOpen ? t(`${done}. Steam est rouvert.`, `${done}. Steam is open again.`) : `${done}.`;
    } catch (e) {
      error = errorMessage(e);
    }
    wrapping = false;
  }

  function open(target: number | "all") {
    app.game = target;
    notice = null;
    saved = false;
  }

  /** Back to the covers, on the game just left. */
  async function back() {
    const left = app.game;
    app.game = null;
    notice = null;
    await tick();
    grid?.querySelector<HTMLElement>(`[data-tile="${left}"]`)?.focus();
  }
</script>

{#snippet messages()}
  {#if error}<Callout kind="danger" title={t("Ça n'a pas marché", "That didn't work")} onclose={() => (error = null)}>{error}</Callout>{/if}
  {#if notice && !error}<Callout kind="success" title={notice} onclose={() => (notice = null)} />{/if}
{/snippet}

{#if info && app.game !== null && (game || app.game === "all")}
  <GamePage {info} {game} {screens} {wrapping} {saved} {messages} onback={back} onedit={edit} onwrap={setWrapped} />
{:else}
  <PageHead title={t("Vos jeux", "Your games")}>
    {#if info && info.games.length > 0}
      <SearchField
        bind:query
        placeholder={t("Rechercher un jeu", "Search a game")}
        onenter={() => query.trim() && found.items[0] && open(found.items[0].appId)}
      />
    {/if}
  </PageHead>
  {@render messages()}

  {#if !info}
    {#if !error}<p class="muted loading"><Spinner />{t("Lecture de vos jeux…", "Reading your games…")}</p>{/if}
  {:else}
    {#if waiting.length > 0}
      <Callout
        kind="warning"
        title={waiting.length > 1
          ? t(`${waiting.length} jeux se lancent sans vos réglages`, `${waiting.length} games launch without your settings`)
          : t(`${waiting[0].name} se lance sans vos réglages`, `${waiting[0].name} launches without your settings`)}
      >
        {info.steamRunning ? t("Steam se ferme quelques secondes, puis se rouvre.", "Steam closes for a few seconds, then reopens.") : ""}
        {#snippet actions()}
          <button class="btn btn--primary" disabled={wrapping} onclick={() => setWrapped(waiting.map((g) => g.appId), true)}>
            {#if wrapping}<Spinner />{/if}{t("Tout activer", "Turn all on")}
          </button>
        {/snippet}
      </Callout>
    {/if}

    <div class="library" bind:this={grid} use:arrows>
    {#if found.empty === "search"}
      <div class="empty">
        <Icon name="loupe" size={48} />
        <p>{t(`Aucun jeu ne s'appelle « ${query.trim()} »`, `No game is called “${query.trim()}”`)}</p>
        <button class="btn" onclick={() => (query = "")}>{t("Tout afficher", "Show all")}</button>
      </div>
    {:else}
      {#if !query.trim() && info.games.length > 0}
        <button class="tile common" data-tile="all" onclick={() => open("all")}>
          <Icon name="reglages" />
          <strong>{t("Réglages de tous les jeux", "Settings for all games")}</strong>
          <span class="common__words">{common.length > 0 ? common.join(", ") : t("chaque jeu décide", "each game decides")}</span>
          <Icon name="chevron" size={18} />
        </button>
      {/if}
      <ul class="grid">
        {#each found.items as entry (entry.appId)}
          {@const custom = info.settings.perGame[String(entry.appId)] !== undefined}
          <li>
            <button class="game" data-tile={entry.appId} onclick={() => open(entry.appId)}>
              <span class="game__cover"><Cover appId={entry.appId} name={entry.name} /></span>
              <span class="game__name">
                {#if entry.wrapped}<span class="game__on"><Icon name="coche" size={16} /></span>{/if}
                <span class="game__title">{entry.name}</span>
                {#if custom}<Icon name="reglages" size={16} />{/if}
                <span class="sr-only">
                  {entry.wrapped ? t(", réglages actifs", ", settings on") : t(", sans vos réglages", ", without your settings")}{custom ? t(", réglages à lui", ", its own settings") : ""}
                </span>
              </span>
            </button>
          </li>
        {/each}
      </ul>
      {#if found.empty === "list"}
        <div class="empty">
          <Icon name="jeux" size={48} />
          <p>{info.steam ? t("Aucun jeu Steam installé", "No Steam game installed") : t("Steam n'est pas installé", "Steam is not installed")}</p>
        </div>
      {/if}
    {/if}
    </div>
  {/if}
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .library {
    display: grid;
    gap: 1.25rem;
  }

  /* settings, not a game: a line, never a cover */
  .common {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    min-height: 4rem;
    padding: 0 1.125rem;
    color: var(--color-heading);
  }

  .common strong {
    flex: none;
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .common__words {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--color-text-muted);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(clamp(9.25rem, 10vw, 11rem), 1fr));
    gap: 1.25rem 0.75rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .game {
    display: grid;
    gap: 0.625rem;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--color-text);
    text-align: left;
    cursor: pointer;
  }

  .game__cover {
    display: block;
    transition: transform var(--duration-fast) var(--ease-out);
  }

  .game:hover .game__cover {
    transform: translateY(-4px);
  }

  .game:hover {
    color: var(--color-heading);
  }

  /* the ring goes around the cover, the name under it */
  .game:focus-visible {
    box-shadow: none;
  }

  .game:focus-visible .game__cover {
    box-shadow: var(--focus-ring);
  }

  .game__name {
    display: flex;
    align-items: flex-start;
    gap: 0.375rem;
    min-width: 0;
    font-weight: 500;
  }

  .game__name > :global(.icon),
  .game__on {
    margin-top: 0.15625rem;
  }

  /* two lines before a name gets cut */
  .game__title {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow-wrap: break-word;
  }

  .game__on {
    line-height: 0;
    color: var(--color-volt);
  }

  .empty {
    display: grid;
    flex: 1;
    align-content: center;
    justify-items: center;
    gap: var(--space-4);
    min-height: 16rem;
    color: var(--color-text-muted);
    font-size: var(--text-lg);
  }

  .empty p {
    color: var(--color-heading);
  }
</style>
