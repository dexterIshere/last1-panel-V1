<!-- Colors: what the settings do to a game, before and after; the four sliders; the
     profiles as pictures (for the screen, or for a game inside its own window only).
     Channels and curves are folded. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { Channel, ColorAdjust, ColorProfile, ColorState, Game, GamesInfo, Output } from "$lib/api/types";
  import { CHANNELS, type ChannelName, DEFAULT_CHANNEL, neutralAdjust, ownChannels, resolve, sameColors, sliders } from "$lib/color";
  import CurveGraph from "$lib/components/colors/CurveGraph.svelte";
  import GameColorWarning from "$lib/components/colors/GameColorWarning.svelte";
  import GamesDialog from "$lib/components/colors/GamesDialog.svelte";
  import Preview from "$lib/components/colors/Preview.svelte";
  import ProfileTile from "$lib/components/colors/ProfileTile.svelte";
  import SaveDialog from "$lib/components/colors/SaveDialog.svelte";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import ApplyBar from "$lib/components/ui/ApplyBar.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Choices from "$lib/components/ui/Choices.svelte";
  import Fold from "$lib/components/ui/Fold.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Setting from "$lib/components/ui/Setting.svelte";
  import Slider from "$lib/components/ui/Slider.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import { num, percent, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { pictures } from "$lib/state/pictures.svelte";
  import { spoken } from "$lib/state/spoken";
  import { arrows } from "$lib/util/arrows";
  import { confirmed } from "$lib/util/confirm";
  import { latest } from "$lib/util/latest";
  import { onMount } from "svelte";

  let outputs = $state<Output[]>([]);
  let selected = $state("");
  let info = $state<ColorState | null>(null);
  let adjust = $state<ColorAdjust>(neutralAdjust());
  let vibrance = $state(50);
  /** Channel shown in the fine settings. */
  let channel = $state<ChannelName>("red");
  let loading = $state(true);
  let error = $state<string | null>(null);
  let applying = $state(false);
  let profiles = $state<ColorProfile[]>([]);
  let tray = $state(true);
  let profileBusy = $state(false);
  let notice = $state<string | null>(null);
  /** Profile to delete, once the player says yes. */
  let deleting = $state<ColorProfile | null>(null);
  let saving = $state(false);
  /** Profile whose games are shown (its id: the list changes under it). */
  let linking = $state<string | null>(null);
  /** Steam games, to link a profile to a game. */
  let games = $state<GamesInfo | null>(null);
  let steamBusy = $state(false);
  /** Warning open for this game, and the pending answer. */
  let riskPrompt = $state<{ game: string; answer: (accepted: boolean) => void } | null>(null);
  const acceptRisk = (game: string) => new Promise<boolean>((answer) => (riskPrompt = { game, answer }));
  function answerRisk(accepted: boolean) {
    riskPrompt?.answer(accepted);
    riskPrompt = null;
  }

  const live = $derived(app.system?.features?.liveColor ?? false);
  /** "All" and per-channel sliders, independent. */
  const layers = $derived(sliders(adjust));
  const own = $derived(ownChannels(layers));
  const CHANNEL_NAMES = $derived({ red: t("Rouge", "Red"), green: t("Vert", "Green"), blue: t("Bleu", "Blue") });

  const colorSender = latest<{ output: string; adjust: ColorAdjust }>(
    (value) => api.setColor(value.output, value.adjust),
    150,
    (e) => (error = errorMessage(e)),
  );
  const vibranceSender = latest<{ output: string; percent: number }>(
    (value) => api.setVibrance(value.output, value.percent),
    250,
    (e) => (error = errorMessage(e)),
  );

  async function load() {
    loading = true;
    error = null;
    try {
      outputs = (await api.outputs()).filter((o) => o.enabled);
      if (!outputs.some((o) => o.name === selected)) selected = outputs[0]?.name ?? "";
    } catch (e) {
      error = errorMessage(e);
    }
    loading = false;
  }

  async function loadOutput(name: string) {
    if (!name) return;
    try {
      const fresh = await api.colorState(name);
      info = fresh;
      adjust = structuredClone(fresh.adjust);
      vibrance = fresh.vibrance;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function loadProfiles() {
    try {
      const fresh = await api.colorProfiles();
      profiles = fresh.profiles;
      tray = fresh.tray;
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function loadGames() {
    try {
      games = await api.games();
    } catch {
      games = null;
    }
  }

  onMount(() => {
    void load();
    void loadProfiles();
    void loadGames();
    pictures.askScene();
    // the reasons only: the sliders stay where the player put them
    return spoken(async (again) => {
      if (!again) return;
      error = notice = null;
      if (selected) info = await api.colorState(selected);
    });
  });

  const profileOf = (game: Game) => games?.settings.perGame[String(game.appId)]?.colorProfile ?? null;
  const gamesOf = (id: string) => games?.games.filter((g) => profileOf(g) === id) ?? [];
  /** Games linked to a profile that still miss the launch option. */
  const unwrapped = $derived(games?.games.filter((g) => !!profileOf(g) && !g.wrapped) ?? []);
  const canLink = $derived(!!games?.colorLayer && (games?.games.length ?? 0) > 0);
  const linked = $derived(profiles.find((p) => p.id === linking) ?? null);

  /** `profile` on every launch of this game, in its own window only (null removes it). */
  async function link(appId: number, profile: ColorProfile | null) {
    const game = games?.games.find((g) => g.appId === appId)?.name ?? "";
    if (profile && !(await acceptRisk(game))) return;
    profileBusy = true;
    error = null;
    notice = null;
    try {
      const result = await api.linkGameColor(appId, profile?.id ?? null);
      await loadGames();
      const name = games?.games.find((g) => g.appId === appId)?.name ?? "";
      if (!result.needsSteamClosed) {
        notice = profile
          ? t(`${name} prendra « ${profile.name} » dès son lancement, dans sa seule fenêtre.`, `${name} will get “${profile.name}” as soon as it starts, in its window only.`)
          : t(`${name} garde les couleurs de l'écran.`, `${name} keeps the screen's colors.`);
      }
    } catch (e) {
      error = errorMessage(e);
    }
    profileBusy = false;
  }

  async function wrapPending() {
    steamBusy = true;
    error = null;
    notice = null;
    try {
      const names = unwrapped.map((g) => g.name).join(", ");
      await api.closeSteamAndWrap(unwrapped.map((g) => g.appId));
      await loadGames();
      notice = t(`Option de lancement mise (${names}) : le profil s'active dès le lancement.`, `Launch option set (${names}): the profile turns on as soon as the game starts.`);
    } catch (e) {
      error = errorMessage(e);
    }
    steamBusy = false;
  }

  $effect(() => {
    loadOutput(selected);
  });

  /** Like the NVIDIA panel: the main sliders ("All") and each channel have their own,
   * none moves the other. A channel slider at default follows "All", otherwise it
   * overrides it for that channel. */
  function update(target: ChannelName | "all", key: keyof Channel, value: number) {
    const next = sliders(adjust);
    (target === "all" ? next.all : next.own[target])[key] = value;
    adjust = resolve(next);
    changed();
  }

  /** These channels go back to "All" (their own sliders reset). */
  function follow(targets: readonly ChannelName[]) {
    const next = sliders(adjust);
    for (const target of targets) next.own[target] = { ...DEFAULT_CHANNEL };
    adjust = resolve(next);
    changed();
  }

  function changed() {
    error = null;
    if (live) colorSender.push({ output: selected, adjust: $state.snapshot(adjust) });
  }

  async function apply() {
    applying = true;
    error = null;
    try {
      const sent = $state.snapshot(adjust);
      await api.setColor(selected, sent);
      info = await api.colorState(selected);
      if (sameColors(adjust, sent)) adjust = structuredClone($state.snapshot(info.adjust));
    } catch (e) {
      error = errorMessage(e);
    }
    applying = false;
  }

  function cancel() {
    if (info) adjust = structuredClone($state.snapshot(info.adjust));
    error = null;
  }

  function setVibrance(value: number) {
    error = null;
    vibranceSender.push({ output: selected, percent: value });
  }

  const near = (a: number, b: number, margin: number) => Math.abs(a - b) < margin;
  /** Profile the screen already has: live settings on Plasma, applied ones on
   * Hyprland (vibrance too, if it's adjustable here). */
  const isCurrent = (p: Pick<ColorProfile, "color" | "vibrance">) =>
    !!info && sameColors(p.color, live ? adjust : info.adjust) && (!!info.vibranceUnavailable || near(p.vibrance, vibrance, 0.5));
  /** Hyprland: settings not on the screen yet. */
  const dirty = $derived(!live && !!info && !sameColors(adjust, info.adjust));

  const NEUTRAL = { color: neutralAdjust(), vibrance: 50 };
  const inGames = (p: ColorProfile) => {
    const names = gamesOf(p.id).map((g) => g.name);
    return names.length > 1 ? t(`Dans ${names.length} jeux`, `In ${names.length} games`) : names.length === 1 ? t(`Dans ${names[0]}`, `In ${names[0]}`) : "";
  };

  /** Saves the shown settings, as a new profile or over `existing`. */
  async function saveProfile(existing: ColorProfile | null, name = "", game: Game | null = null) {
    saving = false;
    profileBusy = true;
    error = null;
    notice = null;
    try {
      const saved = await api.saveColorProfile(existing?.id ?? null, existing?.name ?? (name || game?.name || ""), $state.snapshot(adjust), vibrance);
      await loadProfiles();
      notice = existing
        ? t(`« ${saved.name} » a maintenant ces réglages.`, `“${saved.name}” now has these settings.`)
        : t(`« ${saved.name} » est gardé.`, `“${saved.name}” is kept.`);
      profileBusy = false;
      if (game) await link(game.appId, saved);
    } catch (e) {
      error = errorMessage(e);
    }
    profileBusy = false;
  }

  /** A profile on the screen (null: the defaults). */
  async function applyProfile(id: string | null) {
    profileBusy = true;
    error = null;
    notice = null;
    try {
      await colorSender.flush();
      await vibranceSender.flush();
      await api.applyColorProfile(selected, id);
      await loadOutput(selected);
    } catch (e) {
      error = errorMessage(e);
    }
    profileBusy = false;
  }

  async function deleteProfile(p: ColorProfile) {
    profileBusy = true;
    error = null;
    try {
      await api.deleteColorProfile(p.id);
      await loadProfiles();
      await loadGames();
      notice = t(`« ${p.name} » est supprimé.`, `“${p.name}” is deleted.`);
    } catch (e) {
      error = errorMessage(e);
    }
    profileBusy = false;
  }

  const deletion = confirmed<ColorProfile>((p) => (deleting = p), deleteProfile);

  async function setTray(shown: boolean) {
    error = null;
    tray = shown;
    try {
      await api.setTray(shown);
    } catch (e) {
      tray = !shown;
      error = errorMessage(e);
    }
  }

  const disabled = $derived(!!info?.colorUnavailable);
</script>

<PageHead title={t("Couleurs", "Colors")}>
  {#if outputs.length > 1}
    <Choices label={t("Écran", "Screen")} value={selected} options={outputs.map((o) => ({ value: o.name, label: o.label, icon: "ecran" }))} onchoose={(name) => (selected = name)} />
  {/if}
</PageHead>

{#if loading}
  <p class="muted loading"><Spinner />{t("Lecture des écrans…", "Reading screens…")}</p>
{:else if outputs.length === 0}
  <Callout kind="warning" title={t("Aucun écran à régler", "No screen to set")}>{error ?? ""}</Callout>
{:else}
  {#if error && !dirty}<Callout kind="danger" title={t("Ça n'a pas marché", "That didn't work")} onclose={() => (error = null)}>{error}</Callout>{/if}
  {#if notice && !error}<Callout kind="success" title={notice} onclose={() => (notice = null)} />{/if}
  {#if info?.colorUnavailable}<Callout kind="warning" title={t("Pas de réglage sur cet écran pour l'instant", "No settings on this screen for now")}>{info.colorUnavailable}</Callout>{/if}

  <div class="compare">
    <figure><Preview adjust={NEUTRAL.color} picture={pictures.scene()} /><figcaption>{t("Avant", "Before")}</figcaption></figure>
    <figure><Preview {adjust} {vibrance} picture={pictures.scene()} /><figcaption>{t("Après", "After")}</figcaption></figure>
  </div>

  <section class="sliders tile" aria-label={t("Réglages", "Settings")}>
    <Slider label={t("Luminosité", "Brightness")} value={layers.all.brightness} min={0} max={100} defaultValue={50} format={percent} {disabled} oninput={(v) => update("all", "brightness", v)} />
    <Slider label={t("Contraste", "Contrast")} value={layers.all.contrast} min={0} max={100} defaultValue={50} format={percent} {disabled} oninput={(v) => update("all", "contrast", v)} />
    <Slider label="Gamma" value={layers.all.gamma} min={0.3} max={2.8} step={0.01} defaultValue={1} format={(v) => num(v, 2)} {disabled} oninput={(v) => update("all", "gamma", v)} />
    <Slider
      label={t("Vibrance", "Vibrance")}
      bind:value={vibrance}
      min={0}
      max={100}
      defaultValue={50}
      format={percent}
      disabled={!!info?.vibranceUnavailable}
      hint={info?.vibranceUnavailable}
      oninput={setVibrance}
    />
  </section>

  <section class="block">
    <h2 class="block-title">{t("Profils", "Profiles")}</h2>
    {#if unwrapped.length > 0}
      <Callout kind="warning" title={t("Encore une étape", "One more step")}>
        {t(
          `Steam doit être fermé un instant pour ${unwrapped.map((g) => g.name).join(", ")}.`,
          `Steam must be closed for a moment for ${unwrapped.map((g) => g.name).join(", ")}.`,
        )}
        {#snippet actions()}
          <button class="btn" onclick={wrapPending} disabled={steamBusy}>
            {#if steamBusy}<Spinner />{/if}{games?.steamRunning ? t("Le faire et rouvrir Steam", "Do it and reopen Steam") : t("Terminer", "Finish")}
          </button>
        {/snippet}
      </Callout>
    {/if}
    <ul class="profiles" use:arrows>
      <ProfileTile
        name={t("Par défaut", "Default")}
        adjust={NEUTRAL.color}
        vibrance={NEUTRAL.vibrance}
        current={isCurrent(NEUTRAL)}
        disabled={profileBusy || disabled}
        onapply={() => applyProfile(null)}
      />
      {#each profiles as profile (profile.id)}
        <ProfileTile
          name={profile.name}
          words={inGames(profile)}
          appId={gamesOf(profile.id)[0]?.appId}
          adjust={profile.color}
          vibrance={profile.vibrance}
          current={isCurrent(profile)}
          disabled={profileBusy || disabled}
          onapply={() => applyProfile(profile.id)}
          actions={[
            { label: t("Mettre sur l'écran", "Put on the screen"), icon: "ecran", disabled: profileBusy || disabled, run: () => applyProfile(profile.id) },
            { label: t("Choisir ses jeux", "Choose its games"), icon: "jeux", run: () => (linking = profile.id) },
            { label: t("Y mettre ces réglages", "Give it these settings"), icon: "reglages", disabled: profileBusy, run: () => saveProfile(profile) },
            { label: t("Supprimer", "Delete"), icon: "poubelle", danger: true, disabled: profileBusy, run: () => deletion.ask(profile) },
          ]}
        />
      {/each}
      <li>
        <button class="tile keep" data-tile disabled={profileBusy || !info} onclick={() => (saving = true)}>
          <Icon name="plus" size={32} />{t("Garder ces réglages", "Keep these settings")}
        </button>
      </li>
    </ul>
  </section>

  <div class="folds">
    <Fold
      icon="reglages"
      title={t("Couleur par couleur", "Color by color")}
      words={own.length > 0 ? own.map((c) => CHANNEL_NAMES[c]).join(", ") : t("Rouge, vert et bleu ensemble", "Red, green and blue together")}
    >
      <div class="fine">
        <div class="fine__sliders on-raised">
          <Choices
            label={t("Couleur", "Color")}
            value={channel}
            {disabled}
            options={CHANNELS.map((c) => ({ value: c, label: CHANNEL_NAMES[c], mark: own.includes(c) ? "•" : undefined }))}
            onchoose={(c) => (channel = c)}
          />
          <Slider label={t("Luminosité", "Brightness")} value={layers.own[channel].brightness} min={0} max={100} defaultValue={50} format={percent} {disabled} oninput={(v) => update(channel, "brightness", v)} />
          <Slider label={t("Contraste", "Contrast")} value={layers.own[channel].contrast} min={0} max={100} defaultValue={50} format={percent} {disabled} oninput={(v) => update(channel, "contrast", v)} />
          <Slider label="Gamma" value={layers.own[channel].gamma} min={0.3} max={2.8} step={0.01} defaultValue={1} format={(v) => num(v, 2)} {disabled} oninput={(v) => update(channel, "gamma", v)} />
          <p>
            {t("Un curseur laissé au milieu suit le réglage général.", "A slider left in the middle follows the main setting.")}
            {app.amd
              ? t("Mêmes valeurs que le logiciel AMD (Adrenalin).", "Same values as the AMD Software (Adrenalin).")
              : t("Mêmes valeurs que le panneau NVIDIA.", "Same values as the NVIDIA Control Panel.")}
          </p>
          {#if own.length > 0}
            <button class="btn" onclick={() => follow(own)} {disabled}><Icon name="retour" size={18} />{t("Tout remettre ensemble", "Put all back together")}</button>
          {/if}
        </div>
        <div class="fine__graph"><CurveGraph {adjust} /></div>
      </div>
      {#if info?.replacedProfile}
        <p class="muted">
          {t(
            `Votre profil de couleur (${info.replacedProfile}) est mis de côté ; « Par défaut » le remet.`,
            `Your color profile (${info.replacedProfile}) is set aside; “Default” puts it back.`,
          )}
        </p>
      {/if}
    </Fold>
    <Setting
      icon="horloge"
      label={t("Profils près de l'horloge", "Profiles near the clock")}
      hint={t("Clic droit sur l'icône Last1 Panel : un profil sur l'écran en un clic. Clic gauche : cette fenêtre.", "Right-click the Last1 Panel icon: a profile on the screen in one click. Left-click: this window.")}
    >
      <button class="switch" role="switch" aria-checked={tray} aria-label={t("Profils près de l'horloge", "Profiles near the clock")} onclick={() => setTray(!tray)}></button>
    </Setting>
  </div>

  <ApplyBar shown={dirty} busy={applying} message={t("L'écran peut clignoter un instant.", "The screen may flicker briefly.")} {error} oncancel={cancel} onapply={apply} />
{/if}

{#if saving}
  <SaveDialog games={canLink ? (games?.games ?? []) : []} onclose={() => (saving = false)} onsave={(name, game) => saveProfile(null, name, game)} />
{/if}

{#if linked}
  {@const profile = linked}
  <GamesDialog
    title={t(`Jeux de « ${profile.name} »`, `Games of “${profile.name}”`)}
    info={games}
    busy={profileBusy}
    {error}
    linked={(game) => profileOf(game) === profile.id}
    other={(game) => profiles.find((p) => p.id === profileOf(game))?.name ?? null}
    onlink={(game, on) => link(game.appId, on ? profile : null)}
    onclose={() => (linking = null)}
  />
{/if}

{#if deleting}
  <WarningDialog icon="poubelle" title={t("Supprimer ce profil ?", "Delete this profile?")} confirmLabel={t("Supprimer", "Delete")} oncancel={deletion.no} onconfirm={deletion.yes}>
    <p><strong>{deleting.name}</strong></p>
    {#if gamesOf(deleting.id).length > 0}<p>{t("Ses jeux reprennent les couleurs de l'écran.", "Its games go back to the screen's colors.")}</p>{/if}
  </WarningDialog>
{/if}

{#if riskPrompt}
  <GameColorWarning game={riskPrompt.game} oncancel={() => answerRisk(false)} onconfirm={() => answerRisk(true)} />
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .compare {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 2px;
  }

  figure {
    position: relative;
    height: clamp(11rem, 30vh, 20rem);
    margin: 0;
  }

  figcaption {
    position: absolute;
    bottom: 0;
    left: 0;
    padding: 0.375rem 0.75rem;
    background: var(--color-bg);
    color: var(--color-heading);
    font-weight: 600;
  }

  .sliders {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    gap: var(--space-2) var(--space-5);
    padding: var(--space-3) 1.125rem;
  }

  @media (max-width: 1100px) {
    .sliders {
      grid-template-columns: 1fr 1fr;
    }
  }

  .block,
  .folds {
    display: grid;
    gap: var(--space-3);
  }

  .folds {
    gap: var(--space-2);
  }

  .profiles {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(12.5rem, 1fr));
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .keep {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--space-3);
    width: 100%;
    height: 100%;
    min-height: 8rem;
    color: var(--color-heading);
    font-weight: 600;
  }

  .fine {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 14rem;
    gap: var(--space-6);
  }

  .fine__sliders {
    display: grid;
    align-content: start;
    justify-items: stretch;
    gap: var(--space-2);
    color: var(--color-text-muted);
  }

  .fine__sliders .btn {
    justify-self: start;
    margin-top: var(--space-2);
  }
</style>
