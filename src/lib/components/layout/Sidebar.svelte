<!-- Sidebar: a line per page, the same as in the go-to-linux window (icon, one or
     two words). At the bottom, the update when there's one, the language, Quit. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import Mark from "$lib/components/ui/Mark.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { api, errorMessage } from "$lib/api/ipc";
  import type { IconName } from "$lib/icons";
  import { i18n, t, type Lang } from "$lib/i18n.svelte";
  import { app, type Section } from "$lib/state/app.svelte";
  import { arrows } from "$lib/util/arrows";

  const LANGS: { id: Lang; name: string }[] = [
    { id: "fr", name: "Français" },
    { id: "en", name: "English" },
  ];

  const pages = $derived<{ id: Section; title: string; icon: IconName }[]>([
    { id: "games", title: t("Jeux", "Games"), icon: "jeux" },
    { id: "perf", title: t("Performances", "Performance"), icon: "performances" },
    { id: "clips", title: "Clips", icon: "clips" },
    { id: "colors", title: t("Couleurs", "Colors"), icon: "couleurs" },
    { id: "display", title: t("Écran", "Screen"), icon: "ecran" },
    { id: "mouse", title: t("Souris", "Mouse"), icon: "souris" },
    { id: "gpu", title: t("Carte graphique", "Graphics card"), icon: "carte" },
  ]);

  let updating = $state(false);
  let updateError = $state<string | null>(null);

  /** Installs the new version, Last1 Panel reopens on it. */
  async function installUpdate() {
    updating = true;
    updateError = null;
    try {
      await api.installUpdate();
    } catch (e) {
      updateError = errorMessage(e);
      updating = false;
    }
  }
</script>

<aside class="sidebar">
  <div class="brand">
    <Mark size={32} />
    <strong class="brand__name">Last1 Panel</strong>
  </div>

  <nav aria-label={t("Pages", "Pages")} use:arrows={"button"}>
    <ul>
      {#each pages as page (page.id)}
        <li>
          <button class="item" aria-current={app.section === page.id ? "page" : undefined} onclick={() => app.open(page.id)}>
            <Icon name={page.icon} />{page.title}
          </button>
        </li>
      {/each}
    </ul>
  </nav>

  <div class="foot">
    {#if app.update}
      {#if updateError}<p class="foot__error" role="alert">{updateError}</p>{/if}
      <button class="btn btn--primary" onclick={installUpdate} disabled={updating} title={t(`Version ${app.update}`, `Version ${app.update}`)}>
        {#if updating}<Spinner />{t("Mise à jour…", "Updating…")}{:else}<Icon name="maj" size={18} />{t("Mettre à jour", "Update")}{/if}
      </button>
    {/if}
    <div class="foot__line">
      <div class="lang" role="group" aria-label={t("Langue", "Language")}>
        {#each LANGS as lang (lang.id)}
          <button class="lang__option" aria-pressed={i18n.lang === lang.id} aria-label={lang.name} lang={lang.id} onclick={() => app.setLanguage(lang.id)}>
            {lang.id.toUpperCase()}
          </button>
        {/each}
      </div>
      <button
        class="quit"
        onclick={() => api.quit()}
        title={t(
          "Ferme la fenêtre et l'icône près de l'horloge. Les deux reviennent quand vous rouvrez Last1 Panel.",
          "Closes the window and the icon by the clock. Both come back when you open Last1 Panel again.",
        )}
      >
        <Icon name="eteindre" size={18} />{t("Quitter", "Quit")}
      </button>
    </div>
  </div>
</aside>

<style>
  .sidebar {
    display: flex;
    flex: none;
    flex-direction: column;
    gap: 1.25rem;
    width: 14.5rem;
    padding: 0.75rem;
    overflow-y: auto;
    border-right: var(--border);
    background: var(--color-bg);
  }

  .brand {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: 0.75rem 0.875rem 0.25rem;
  }

  .brand__name {
    color: var(--color-heading);
    font: var(--weight-display) 1.125rem / 1.2 var(--font-display);
    letter-spacing: var(--tracking-tight);
  }

  ul {
    display: grid;
    gap: 0.25rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 0.875rem;
    width: 100%;
    min-height: 3rem;
    padding: 0 0.875rem;
    border: 0;
    background: transparent;
    color: var(--color-text-muted);
    font-size: 0.9375rem;
    text-align: left;
    cursor: pointer;
    transition: background var(--duration-fast) var(--ease-out);
  }

  .item:hover {
    background: var(--color-surface);
  }

  .item[aria-current="page"] {
    background: var(--color-surface-raised);
    color: var(--color-heading);
    font-weight: 600;
  }

  .foot {
    display: grid;
    gap: var(--space-2);
    margin-top: auto;
  }

  .foot__error {
    padding: 0 0.875rem;
    color: var(--color-danger);
    font-size: var(--text-sm);
  }

  .foot__line {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .lang {
    display: flex;
  }

  .lang__option,
  .quit {
    min-width: 2.5rem;
    min-height: 2.5rem;
    border: 0;
    background: transparent;
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .lang__option {
    padding: 0 0.625rem;
  }

  .lang__option:first-child {
    padding-left: 0.875rem;
  }

  .lang__option[aria-pressed="true"] {
    color: var(--color-heading);
    font-weight: 700;
  }

  .quit {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    padding: 0 0.75rem;
  }

  .lang__option:hover,
  .quit:hover {
    background: var(--color-surface);
    color: var(--color-heading);
  }

  @media (forced-colors: active) {
    .item[aria-current="page"] {
      outline: 1px solid Highlight;
    }
  }
</style>
