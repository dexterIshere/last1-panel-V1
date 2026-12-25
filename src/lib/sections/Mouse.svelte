<!-- Mouse: a drawing of it, the DPI stages and polling rate kept in gaming mice (like
     G HUB), then acceleration and sensitivity for every mouse (desktop). -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { MouseState } from "$lib/api/types";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import GamingMouseCard from "$lib/components/mouse/GamingMouseCard.svelte";
  import MouseDrawing from "$lib/components/mouse/MouseDrawing.svelte";
  import ApplyBar from "$lib/components/ui/ApplyBar.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Setting from "$lib/components/ui/Setting.svelte";
  import Slider from "$lib/components/ui/Slider.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { num, t } from "$lib/i18n.svelte";
  import { differs, draftOf, type MouseDraft } from "$lib/mouse";
  import { app } from "$lib/state/app.svelte";
  import { spoken } from "$lib/state/spoken";
  import { onMount } from "svelte";

  let info = $state<MouseState | null>(null);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let acceleration = $state(true);
  /** Pointer multiplier (libinput speed + 1). */
  let factor = $state(1);
  let drafts = $state<Record<string, MouseDraft>>({});
  let saving = $state(false);
  let installing = $state(false);

  const pointer = $derived(info?.pointer ?? null);
  const ratbag = $derived(info?.ratbag ?? null);
  const changed = $derived((ratbag?.mice ?? []).filter((mouse) => differs(mouse, drafts[mouse.id])));

  function reset() {
    drafts = Object.fromEntries((ratbag?.mice ?? []).map((m) => [m.id, draftOf(m)]));
  }

  async function load() {
    try {
      info = await api.mouseState();
      acceleration = info.pointer.acceleration;
      factor = Math.min(2, Math.max(0.1, info.pointer.speed + 1));
      reset();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      loading = false;
    }
  }

  async function savePointer() {
    error = null;
    try {
      await api.setPointer(acceleration, Math.round((factor - 1) * 1000) / 1000);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function save() {
    saving = true;
    error = null;
    try {
      for (const mouse of changed) {
        const draft = $state.snapshot(drafts[mouse.id]);
        await api.setMouseHardware(mouse.id, draft.dpis, draft.active, draft.rate);
      }
      await load();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      saving = false;
    }
  }

  async function installRatbag() {
    installing = true;
    error = null;
    try {
      await api.installRatbag();
      await load();
    } catch (e) {
      error = errorMessage(e);
    } finally {
      installing = false;
    }
  }

  onMount(() =>
    spoken(async (again) => {
      if (!again || !info) return load();
      error = null;
      // the drafts stay
      info = await api.mouseState();
    }),
  );
</script>

<PageHead title={t("Votre souris", "Your mouse")} />

{#if error && changed.length === 0}<Callout kind="danger" title={t("Réglage refusé", "Setting refused")} onclose={() => (error = null)}>{error}</Callout>{/if}

{#if loading}
  <p class="muted loading"><Spinner />{t("Lecture des souris…", "Reading mice…")}</p>
{:else if pointer && ratbag}
  {#each ratbag.mice as mouse (mouse.id)}
    {#if drafts[mouse.id]}<GamingMouseCard {mouse} bind:draft={drafts[mouse.id]} />{/if}
  {:else}
    <section class="hero tile">
      <div class="drawing"><MouseDrawing /></div>
      <div class="hero__text">
        <h2>{pointer.mice.length === 1 ? pointer.mice[0] : t("Toutes vos souris", "All your mice")}</h2>
        {#if pointer.mice.length > 1}<p class="muted">{pointer.mice.join(", ")}</p>{/if}
        {#if ratbag.installed}
          <p>
            {pointer.mice.length > 1
              ? t("Leurs DPI se règlent avec leurs propres boutons.", "Their DPI is set with their own buttons.")
              : t("Ses DPI se règlent avec ses propres boutons.", "Its DPI is set with its own buttons.")}
          </p>
        {:else if app.system?.tools.pacman}
          <p>{t("Souris de jeu ? Réglez ses DPI d'ici.", "Gaming mouse? Set its DPI from here.")}</p>
          <button class="btn btn--primary btn--lg" onclick={installRatbag} disabled={installing}>
            {#if installing}<Spinner />{t("Installation…", "Installing…")}{:else}{t("Activer les DPI", "Turn on DPI")}{/if}
          </button>
        {:else}
          <p>{t("Souris de jeu ? Installez libratbag depuis votre système, puis revenez ici.", "Gaming mouse? Install libratbag from your system, then come back here.")}</p>
        {/if}
      </div>
    </section>
  {/each}

  <div class="settings">
    {#if pointer.unavailable}
      <Callout kind="warning" title={t("Réglage du bureau indisponible", "Desktop setting unavailable")}>{pointer.unavailable}</Callout>
    {:else}
      <Setting
        icon="puissance"
        label={t("Accélération", "Acceleration")}
        tag={acceleration ? t("mieux coupée pour jouer", "better off for gaming") : undefined}
        hint={t(
          "Avec elle, un geste rapide envoie le curseur plus loin qu'un geste lent : la visée change. Sans elle, le même geste donne toujours la même distance.",
          "With it, a fast move sends the cursor further than a slow one: aim changes. Without it, the same move always covers the same distance.",
        )}
      >
        <button
          class="switch"
          role="switch"
          aria-checked={acceleration}
          aria-label={t("Accélération", "Acceleration")}
          onclick={() => {
            acceleration = !acceleration;
            void savePointer();
          }}
        ></button>
      </Setting>
      <div class="speed tile">
        <Icon name="souris" />
        <Slider
          label={t("Vitesse du curseur", "Cursor speed")}
          bind:value={factor}
          min={0.1}
          max={2}
          step={0.05}
          defaultValue={1}
          format={(v) => `× ${num(v, 2)}`}
          onchange={savePointer}
          hint={t("Sur le bureau. Pour viser dans un jeu, réglez plutôt les DPI de la souris ou la sensibilité du jeu.", "On the desktop. For aiming in a game, rather set the mouse's DPI or the game's sensitivity.")}
        />
      </div>
    {/if}
  </div>

  <ApplyBar
    shown={changed.length > 0}
    busy={saving}
    message={t("Gardé dans la souris, même sur un autre PC.", "Kept in the mouse, even on another PC.")}
    applyLabel={t("Mettre dans la souris", "Put in the mouse")}
    {error}
    oncancel={() => {
      error = null;
      reset();
    }}
    onapply={save}
  />
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .hero {
    display: grid;
    grid-template-columns: clamp(9rem, 20vw, 13rem) minmax(0, 1fr);
    align-items: center;
    gap: clamp(1rem, 3vw, 2.5rem);
    padding: 1.5rem;
  }

  .hero__text {
    display: grid;
    justify-items: start;
    gap: var(--space-4);
    font-size: var(--text-lg);
  }

  .hero h2 {
    font-size: var(--text-2xl);
  }

  .settings {
    display: grid;
    gap: var(--space-2);
  }

  .speed {
    display: grid;
    grid-template-columns: 1.5rem minmax(0, 1fr);
    gap: 0.875rem;
    padding: var(--space-3) 1.125rem;
    color: var(--color-heading);
  }

  .speed > :global(.icon) {
    margin-top: var(--space-2);
  }
</style>
