<!-- Games a profile turns on in: a click links one, another unlinks it. -->
<script lang="ts">
  import type { Game, GamesInfo } from "$lib/api/types";
  import Cover from "$lib/components/Cover.svelte";
  import Dialog from "$lib/components/ui/Dialog.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import { t } from "$lib/i18n.svelte";
  import { arrows } from "$lib/util/arrows";

  let {
    title,
    info,
    linked,
    other,
    busy,
    error,
    onlink,
    onclose,
  }: {
    title: string;
    info: GamesInfo | null;
    linked: (game: Game) => boolean;
    /** Name of the other profile this game has. */
    other: (game: Game) => string | null;
    busy: boolean;
    error: string | null;
    onlink: (game: Game, on: boolean) => void;
    onclose: () => void;
  } = $props();
</script>

<Dialog {title} size="large" {onclose}>
  {#if info && !info.colorLayer}
    <p>{t("Il manque un composant de Last1 Panel : réinstallez-le depuis last1.fun pour mettre un profil dans un jeu.", "A part of Last1 Panel is missing: reinstall it from last1.fun to put a profile in a game.")}</p>
  {:else if !info || info.games.length === 0}
    <p>{t("Aucun jeu Steam installé.", "No Steam game installed.")}</p>
  {:else}
    <p>{t("Le profil s'active avec le jeu, dans sa seule fenêtre. Touche Arrêt défil : coupé ou remis.", "The profile turns on with the game, in its window only. Scroll Lock key: off or back on.")}</p>
    {#if error}<p class="error" role="alert"><Icon name="erreur" size={20} />{error}</p>{/if}
    <ul use:arrows={"[role=switch]"}>
      {#each info.games as game (game.appId)}
        {@const on = linked(game)}
        <li>
          <button class="tile" role="switch" aria-checked={on} disabled={busy} onclick={() => onlink(game, !on)}>
            <span class="cover"><Cover appId={game.appId} name={game.name} /></span>
            <span class="text">
              <strong>{game.name}</strong>
              {#if !on && other(game)}<span>{other(game)}</span>{/if}
            </span>
            {#if on}<span class="on"><Icon name="coche" size={20} /></span>{/if}
          </button>
        </li>
      {/each}
    </ul>
    <p class="warn">{t("Jeux en ligne : filtres d'image parfois interdits par leurs règles, à vos risques.", "Online games: image filters are sometimes forbidden by their rules, at your own risk.")}</p>
  {/if}
</Dialog>

<style>
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(18rem, 1fr));
    gap: var(--space-2);
    max-height: min(24rem, 50vh);
    margin: 0 -4px;
    padding: 4px;
    overflow-y: auto;
    list-style: none;
  }

  button.tile {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    width: 100%;
    padding-right: var(--space-4);
    background: var(--color-surface-raised);
  }

  button.tile:hover:not(:disabled) {
    background: var(--color-border);
  }

  .cover {
    flex: none;
    width: 3rem;
  }

  .text {
    display: grid;
    flex: 1;
    min-width: 0;
    font-size: var(--text-sm);
  }

  strong {
    overflow: hidden;
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .error {
    display: flex;
    gap: var(--space-2);
    color: var(--color-danger);
  }

  .on {
    line-height: 0;
    color: var(--color-volt);
  }
</style>
