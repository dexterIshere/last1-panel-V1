<!-- Games: global and per-game "3D settings", applied at launch by last1-panel-cli. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { FrameGenGame, GameProfile, GamesInfo, LowLatency, Output, Toggle } from "$lib/api/types";
  import SectionHeader from "$lib/components/layout/SectionHeader.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import GameColorWarning from "$lib/components/colors/GameColorWarning.svelte";
  import { locale, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { Check, Copy, Search } from "@lucide/svelte";

  const EMPTY: GameProfile = {
    fpsLimit: null,
    vsync: "app",
    lowLatency: "app",
    anisotropic: null,
    dlssLatest: null,
    dlssIndicator: null,
    smoothMotion: null,
    frameGeneration: null,
    hdr: null,
    overlay: null,
    colorProfile: null,
  };

  let info = $state<GamesInfo | null>(null);
  let saved = $state("");
  /** null means all games. */
  let selected = $state<number | null>(null);
  let query = $state("");
  let loading = $state(true);
  let saving = $state(false);
  let wrapping = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let copied = $state(false);
  /** DLSS: latest version picked, waiting on the warning. */
  let dlssWarning = $state<{ select: HTMLSelectElement; previous: string } | null>(null);
  /** Color profile picked for the game, waiting on the warning. */
  let colorWarning = $state<{ select: HTMLSelectElement; previous: string; value: string } | null>(null);
  const colorValue = (p: GameProfile) => (p.colorProfile === null ? "inherit" : p.colorProfile === "" ? "screen" : p.colorProfile);
  const fromColorValue = (value: string) => (value === "inherit" ? null : value === "screen" ? "" : value);

  function chooseColor(select: HTMLSelectElement) {
    if (select.value === "inherit" || select.value === "screen") edit("colorProfile", fromColorValue(select.value));
    else colorWarning = { select, previous: colorValue(profile), value: select.value };
  }

  const tools = $derived(app.system?.tools);
  const nvidia = $derived(app.nvidia);
  /** Screens: in HDR, and HDR capable (game HDR depends on it). */
  let screens = $state<Output[]>([]);
  const hdrScreen = $derived(screens.some((s) => s.enabled && s.hdr === true));
  const hdrCapable = $derived(screens.some((s) => s.enabled && s.hdr !== null));
  const games = $derived(info?.games.filter((g) => g.name.toLowerCase().includes(query.trim().toLowerCase())) ?? []);
  const game = $derived(info?.games.find((g) => g.appId === selected) ?? null);
  const dirty = $derived(info ? JSON.stringify(info.settings) !== saved : false);

  /** Shown profile: global, or the game's (created on first change). */
  const profile = $derived.by((): GameProfile => {
    if (!info) return EMPTY;
    if (selected === null) return info.settings.global;
    return info.settings.perGame[String(selected)] ?? { ...EMPTY };
  });

  /** Game HDR as it'll launch: "On" here or for all games. */
  const hdrWanted = $derived((selected === null ? profile.hdr : (profile.hdr ?? info?.settings.global.hdr ?? null)) === true);

  /** Last1 Panel frame gen (testers), off unless the tester turns it on. */
  const frameGen = $derived(info?.frameGen ?? null);
  const fgWanted = $derived((selected === null ? profile.frameGeneration : (profile.frameGeneration ?? info?.settings.global.frameGeneration ?? null)) === true);
  /** Smooth Motion works here and is wanted: used where it applies, our own frame gen otherwise. */
  const smoothOn = $derived(nvidia && (info?.smoothMotion ?? false) && (selected === null ? profile.smoothMotion : (profile.smoothMotion ?? info?.settings.global.smoothMotion ?? null)) === true);
  /** Last session with it: this game, or the most recent overall. */
  const fgLast = $derived.by((): FrameGenGame | null => {
    const games = frameGen?.lastGames ?? [];
    if (selected === null) return games.reduce<FrameGenGame | null>((last, g) => (last === null || g.when > last.when ? g : last), null);
    return games.find((g) => g.game === String(selected)) ?? null;
  });
  const count = (n: number) => n.toLocaleString(locale());

  /** Last session in one sentence: frames added, or why it stayed out of the way. */
  function fgSummary(last: FrameGenGame): string {
    const name = selected === null ? (info?.games.find((g) => String(g.appId) === last.game)?.name ?? last.game) : null;
    const date = new Date(last.when * 1000).toLocaleString(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
    const head = name ? t(`Dernière partie (${name}, ${date}) : `, `Last game (${name}, ${date}): `) : t(`Dernière partie (${date}) : `, `Last game (${date}): `);
    if (!last.loaded) return head + t("elle ne s'est pas chargée.", "it did not load.");
    if (last.generated !== null && last.generated > 0 && last.presents !== null)
      return head + t(`${count(last.generated)} images ajoutées, ${count(last.presents)} affichées en tout.`, `${count(last.generated)} frames added, ${count(last.presents)} shown in all.`);
    if (last.heldBack || last.generated === 0) return head + t("restée en retrait, aucune image ajoutée.", "held back, no frame added.");
    return head + t("partie en cours, ou arrêtée net.", "game still running, or stopped abruptly.");
  }

  async function load() {
    loading = true;
    api.outputs().then((list) => (screens = list)).catch(() => undefined);
    try {
      info = await api.games();
      info.settings.global = { ...EMPTY, ...info.settings.global };
      saved = JSON.stringify(info.settings);
    } catch (e) {
      error = errorMessage(e);
    }
    loading = false;
  }

  $effect(() => {
    load();
  });

  function edit<K extends keyof GameProfile>(key: K, value: GameProfile[K]) {
    if (!info) return;
    if (selected === null) {
      info.settings.global[key] = value;
    } else {
      const id = String(selected);
      const next = { ...EMPTY, ...info.settings.perGame[id], [key]: value };
      info.settings.perGame[id] = next;
      // game is back on global settings, nothing to keep
      if (JSON.stringify(next) === JSON.stringify(EMPTY)) delete info.settings.perGame[id];
    }
  }

  async function save() {
    if (!info) return;
    saving = true;
    error = null;
    try {
      await api.saveGameSettings($state.snapshot(info.settings));
      saved = JSON.stringify(info.settings);
      notice = t("Enregistré : appliqué au prochain lancement du jeu.", "Saved: applied the next time the game starts.");
    } catch (e) {
      error = errorMessage(e);
    }
    saving = false;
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
      const reopened = steamWasOpen ? t(" Steam a été rouvert.", " Steam was reopened.") : "";
      notice =
        (wrapped
          ? t(`Option de lancement mise (${count} changement${count > 1 ? "s" : ""}).`, `Launch option set (${count} change${count > 1 ? "s" : ""}).`)
          : t("Option de lancement retirée.", "Launch option removed.")) + reopened;
    } catch (e) {
      error = errorMessage(e);
    }
    wrapping = false;
  }

  async function copyOption() {
    if (!info) return;
    await navigator.clipboard.writeText(info.launchOption).catch(() => undefined);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  // three-state pick: "same as all games" (per game) or "game setting" (global)
  const inherit = $derived(selected === null ? t("Réglage du jeu", "Game setting") : t("Comme tous les jeux", "Same as all games"));
  const boolValue = (v: boolean | null) => (v === null ? "inherit" : v ? "on" : "off");
  const fromBool = (v: string) => (v === "inherit" ? null : v === "on");

  /** A different DLSS version than the game's own can get you banned online,
   * so the player has to accept that first. */
  function chooseDlss(select: HTMLSelectElement) {
    if (select.value === "on") {
      dlssWarning = { select, previous: boolValue(profile.dlssLatest) };
    } else {
      edit("dlssLatest", fromBool(select.value));
    }
  }
</script>

<SectionHeader
  title={t("Réglages 3D / de vos jeux", "Your games' / 3D settings")}
  lead={t(
    app.amd
      ? "Les réglages graphiques du logiciel AMD (Adrenalin) : pour tous les jeux, ou jeu par jeu. Ils s'appliquent au lancement, par l'option Steam de Last1 Panel."
      : "Les « Paramètres 3D » du panneau NVIDIA : pour tous les jeux, ou jeu par jeu. Ils s'appliquent au lancement, par l'option Steam de Last1 Panel.",
    app.amd
      ? "The AMD Software (Adrenalin) graphics settings: for all games, or game by game. They apply at launch, through Last1 Panel's Steam launch option."
      : "The NVIDIA Control Panel “3D Settings”: for all games, or game by game. They apply at launch, through Last1 Panel's Steam launch option.",
  )}
>
  {#snippet actions()}
    <button class="btn btn--primary" onclick={save} disabled={!dirty || saving}>
      {#if saving}<Spinner />{/if}{t("Enregistrer", "Save")}
    </button>
  {/snippet}
</SectionHeader>

{#if error}<Callout kind="danger" title={t("Action impossible", "Action failed")}>{error}</Callout>{/if}
{#if notice && !error}<Callout kind="success">{notice}</Callout>{/if}

<!-- yes/no pick: for all games "no" is the default, a single game can also
     follow "All games" -->
{#snippet boolOptions(on: string, off: string)}
  {#if selected === null}
    <option value="inherit">{off}</option>
    <option value="on">{on}</option>
  {:else}
    <option value="inherit">{inherit}</option>
    <option value="on">{on}</option>
    <option value="off">{off}</option>
  {/if}
{/snippet}

{#if loading}
  <p class="muted"><Spinner /> {t("Lecture de la bibliothèque Steam…", "Reading the Steam library…")}</p>
{:else if info}
  {#if info.steamRunning && info.games.some((g) => !g.wrapped)}
    <Callout kind="info" title={t("Steam est ouvert", "Steam is open")}>
      <div class="steam">
        <span>
          {t(
            "Pour mettre son option de lancement, Last1 Panel ferme Steam quelques secondes, puis le rouvre (jamais pendant un jeu). Les réglages, eux, s'enregistrent Steam ouvert.",
            "To set its launch option, Last1 Panel closes Steam for a few seconds, then reopens it (never during a game). Settings can be saved with Steam open.",
          )}
        </span>
        <button class="btn btn--primary" disabled={wrapping} onclick={() => setWrapped(info!.games.map((g) => g.appId), true)}>
          {#if wrapping}<Spinner />{/if}{t("Fermer Steam, activer tous les jeux, le rouvrir", "Close Steam, turn on all games, reopen it")}
        </button>
      </div>
    </Callout>
  {/if}

  <div class="layout">
    <aside class="panel list">
      <label class="search">
        <Search size={16} />
        <input type="search" placeholder={t("Rechercher un jeu", "Search a game")} bind:value={query} />
      </label>
      <ul>
        <li>
          <button class="item" aria-current={selected === null ? "true" : undefined} onclick={() => (selected = null)}>
            <span class="item__name">{t("Tous les jeux", "All games")}</span>
            <span class="item__meta">{t("Réglages globaux", "Global settings")}</span>
          </button>
        </li>
        {#each games as entry (entry.appId)}
          <li>
            <button class="item" aria-current={selected === entry.appId ? "true" : undefined} onclick={() => (selected = entry.appId)}>
              <span class="item__name">{entry.name}</span>
              <span class="item__meta">
                {#if entry.wrapped}<span class="badge badge--success">{t("Actif", "Active")}</span>{/if}
                {#if info.settings.perGame[String(entry.appId)]}<span class="badge badge--info">{t("Réglé", "Custom")}</span>{/if}
              </span>
            </button>
          </li>
        {:else}
          <li class="empty muted">{info.steam ? t("Aucun jeu Steam installé.", "No Steam game installed.") : t("Steam n'est pas installé.", "Steam is not installed.")}</li>
        {/each}
      </ul>
    </aside>

    <section class="panel card">
      <div class="card__head">
        <div>
          <h2>{game ? game.name : t("Tous les jeux", "All games")}</h2>
          <p class="field__hint">
            {game
              ? t("Ce que vous ne réglez pas ici suit « Tous les jeux ».", "What you don't set here follows “All games”.")
              : t("Pour chaque jeu lancé avec Last1 Panel, sauf réglage propre au jeu.", "For every game launched with Last1 Panel, unless the game has its own setting.")}
          </p>
        </div>
        {#if game}
          <button class="btn" disabled={wrapping} onclick={() => setWrapped([game.appId], !game.wrapped)}>
            {#if wrapping}<Spinner />{/if}{game.wrapped ? t("Désactiver pour ce jeu", "Turn off for this game") : t("Activer pour ce jeu", "Turn on for this game")}
          </button>
        {:else}
          <button class="btn" disabled={wrapping || info.games.length === 0} onclick={() => setWrapped(info!.games.map((g) => g.appId), true)}>
            {#if wrapping}<Spinner />{/if}{t("Activer pour tous les jeux", "Turn on for all games")}
          </button>
        {/if}
      </div>

      <div class="grid">
        <label class="field">
          <span class="field__label">{t("Images par seconde max.", "Max frame rate")}</span>
          <select
            value={profile.fpsLimit === null ? "inherit" : String(profile.fpsLimit)}
            onchange={(e) => edit("fpsLimit", e.currentTarget.value === "inherit" ? null : Number(e.currentTarget.value))}
          >
            <option value="inherit">{selected === null ? t("Sans limite", "Unlimited") : inherit}</option>
            {#if selected !== null}<option value="0">{t("Sans limite", "Unlimited")}</option>{/if}
            {#each [30, 60, 72, 90, 117, 120, 141, 144, 162, 165, 180, 237, 240] as fps (fps)}<option value={String(fps)}>{fps}</option>{/each}
          </select>
          <span class="field__hint">{t(`Avec ${app.vrrName}, 3 de moins que la fréquence de l'écran.`, `With ${app.vrrName}, 3 below the screen's refresh rate.`)}</span>
        </label>

        <label class="field">
          <span class="field__label">{t("Synchronisation verticale", "Vertical sync")}</span>
          <select value={profile.vsync} onchange={(e) => edit("vsync", e.currentTarget.value as Toggle)}>
            <option value="app">{inherit}</option>
            <option value="on">{t("Activée", "On")}</option>
            <option value="off">{t("Désactivée", "Off")}</option>
          </select>
        </label>

        <label class="field">
          <span class="field__label">{t("Mode de faible latence", "Low latency mode")}</span>
          <select value={profile.lowLatency} onchange={(e) => edit("lowLatency", e.currentTarget.value as LowLatency)}>
            <option value="app">{inherit}</option>
            <option value="on">{t("Activé", "On")}</option>
            {#if nvidia}<option value="ultra">{t("Ultra (avec NVIDIA Reflex)", "Ultra (with NVIDIA Reflex)")}</option>{/if}
          </select>
          <span class="field__hint">
            {t("Une seule image préparée d'avance : moins de latence, mais moins d'images par seconde quand le processeur limite.", "Only one frame prepared ahead: less latency, but fewer frames when the CPU is the limit.")}
            {#if nvidia}{t("Inutile pour les jeux avec NVIDIA Reflex.", "Not needed for games with NVIDIA Reflex.")}{/if}
          </span>
        </label>

        <label class="field">
          <span class="field__label">{t("Filtrage anisotrope", "Anisotropic filtering")}</span>
          <select
            value={profile.anisotropic === null ? "inherit" : String(profile.anisotropic)}
            onchange={(e) => edit("anisotropic", e.currentTarget.value === "inherit" ? null : Number(e.currentTarget.value))}
          >
            <option value="inherit">{inherit}</option>
            {#if selected !== null}<option value="0">{t("Réglage du jeu", "Game setting")}</option>{/if}
            {#each [2, 4, 8, 16] as level (level)}<option value={String(level)}>{level}×</option>{/each}
          </select>
        </label>

        {#if nvidia}
          <label class="field">
            <span class="field__label">{t("DLSS : dernière version", "DLSS: latest version")}</span>
            <select value={boolValue(profile.dlssLatest)} onchange={(e) => chooseDlss(e.currentTarget)}>
              {@render boolOptions(t("Activée", "On"), t("Version du jeu", "Game's version"))}
            </select>
            <span class="field__hint">
              {t("Comme « Remplacement DLSS » de l'application NVIDIA (RTX).", "Like the NVIDIA app's “DLSS Override” (RTX).")}
              <strong class="risk">{t("Jeux en ligne : risque de bannissement, à vos risques.", "Online games: risk of a ban, at your own risk.")}</strong>
            </span>
          </label>

          <label class="field">
            <span class="field__label">{t("Indicateur DLSS", "DLSS indicator")}</span>
            <select value={boolValue(profile.dlssIndicator)} onchange={(e) => edit("dlssIndicator", fromBool(e.currentTarget.value))}>
              {@render boolOptions(t("Affiché", "Shown"), t("Caché", "Hidden"))}
            </select>
            <span class="field__hint">{t("Version du DLSS en jeu (Proton CachyOS).", "DLSS version in game (Proton CachyOS).")}</span>
          </label>

          {#if info?.smoothMotion}
            <label class="field">
              <span class="field__label">Smooth Motion</span>
              <select value={boolValue(profile.smoothMotion)} onchange={(e) => edit("smoothMotion", fromBool(e.currentTarget.value))}>
                {@render boolOptions(t("Activé", "On"), t("Désactivé", "Off"))}
              </select>
              <span class="field__hint">{t("Images générées par le pilote, dans les jeux où il agit (Vulkan, DirectX, 64 bits). Le relevé de chaque partie dit s'il a agi.", "Driver frame generation, in games where it works (Vulkan, DirectX, 64-bit). Each session's report says whether it worked.")}</span>
            </label>
          {/if}
        {/if}

        {#if frameGen}
          <label class="field">
            <span class="field__label">{t("Génération d'images", "Frame generation")} <span class="badge badge--info">{t("Essai", "Test")}</span></span>
            <select
              value={selected === null ? (profile.frameGeneration === true ? "on" : "inherit") : boolValue(profile.frameGeneration)}
              disabled={!frameGen.installed}
              onchange={(e) => edit("frameGeneration", fromBool(e.currentTarget.value))}
            >
              {@render boolOptions(t("Activée", "On"), t("Désactivée", "Off"))}
            </select>
            <span class="field__hint">
              {#if !frameGen.installed}
                {t("Absente de cette installation : réinstallez Last1 Panel.", "Missing from this installation: reinstall Last1 Panel.")}
              {:else if fgWanted && frameGen.lsfg}
                <strong class="risk">{t("Lossless Scaling (lsfg-vk) est installé : il ajoute déjà des images, celle de Last1 Panel ne s'applique pas.", "Lossless Scaling (lsfg-vk) is installed: it already adds frames, Last1 Panel's does not apply.")}</strong>
              {:else if fgWanted && frameGen.slowScreen !== null}
                <strong class="risk">{t(`Votre écran montre ${frameGen.slowScreen} images par seconde : pas de place pour d'autres, vos jeux gardent les leurs.`, `Your screen shows ${frameGen.slowScreen} frames a second: no room for more, your games keep their own.`)}</strong>
              {:else if fgWanted && smoothOn}
                {t("Smooth Motion passe d'abord là où il agit ; celle de Last1 Panel prend le relais dans les autres jeux.", "Smooth Motion comes first where it works; Last1 Panel's takes over in other games.")}
                <strong class="risk">{t("Jeux en ligne : ajout au jeu parfois interdit, à vos risques.", "Online games: additions to the game are sometimes forbidden, at your own risk.")}</strong>
              {:else if fgWanted}
                {t("Images ajoutées entre celles du jeu pour plus de fluidité, par Last1 Panel.", "Frames added between the game's for smoother motion, by Last1 Panel.")}
                <strong class="risk">{t("Jeux en ligne : ajout au jeu parfois interdit, à vos risques.", "Online games: additions to the game are sometimes forbidden, at your own risk.")}</strong>
              {:else}
                {t("Désactivée par défaut, le temps de l'essai. Activez-la pour l'essayer, jeu par jeu ou pour tous.", "Off by default during the test. Turn it on to try it, game by game or for all games.")}
              {/if}
              {#if frameGen.installed}
                <span class="fg-last">
                  {fgLast ? fgSummary(fgLast) : t("Pas encore de partie avec elle.", "No game played with it yet.")}
                  {#if fgLast?.heldBack}<code class="mono fg-why">{fgLast.heldBack}</code>{/if}
                </span>
              {/if}
            </span>
          </label>
        {/if}

        <label class="field">
          <span class="field__label">HDR</span>
          <select value={boolValue(profile.hdr)} onchange={(e) => edit("hdr", fromBool(e.currentTarget.value))}>
            {@render boolOptions(t("Activé", "On"), t("Automatique", "Automatic"))}
          </select>
          {#if hdrWanted && !hdrScreen}
            <span class="field__hint">
              <strong class="risk">{hdrCapable
                ? t("L'écran n'est pas en HDR : le jeu ne peut pas l'être.", "The screen isn't in HDR: the game can't be.")
                : t("Aucun écran HDR branché.", "No HDR screen plugged in.")}</strong>
              {#if hdrCapable}<button class="link" onclick={() => (app.section = "display")}>{t("Mettre l'écran en HDR", "Turn on screen HDR")}</button>{/if}
            </span>
          {:else}
            <span class="field__hint">
              {t(
                "« Automatique » : en HDR quand l'écran l'est (Matériel › Écran). Proton 10 ou plus récent (Proton CachyOS, GE-Proton).",
                "“Automatic”: in HDR when the screen is (Hardware › Screen). Proton 10 or newer (Proton CachyOS, GE-Proton).",
              )}
            </span>
          {/if}
        </label>

        <label class="field">
          <span class="field__label">{t("Couleurs dans le jeu", "In-game colors")}</span>
          <select
            value={colorValue(profile)}
            disabled={!info.colorLayer || (info.colorProfiles.length === 0 && profile.colorProfile === null)}
            onchange={(e) => chooseColor(e.currentTarget)}
          >
            <option value="inherit">{selected === null ? t("Celles de l'écran", "The screen's") : inherit}</option>
            {#if selected !== null}<option value="screen">{t("Celles de l'écran", "The screen's")}</option>{/if}
            {#each info.colorProfiles as color (color.id)}<option value={color.id}>{color.name}</option>{/each}
          </select>
          <span class="field__hint">
            {#if !info.colorLayer}
              {t("Couche Vulkan vkBasalt de Last1 Panel absente : réinstallez Last1 Panel.", "Last1 Panel's vkBasalt Vulkan layer is missing: reinstall Last1 Panel.")}
            {:else if info.colorProfiles.length === 0}
              {t("Enregistrez d'abord un profil dans Couleurs.", "Save a profile in Colors first.")}
            {:else}
              {t("Dans la seule fenêtre du jeu (Proton et jeux Vulkan). Touche Arrêt défil : profil coupé ou remis.", "In the game window only (Proton and Vulkan games). Scroll Lock key: profile off or back on.")}
              <strong class="risk">{t("Jeux en ligne : filtres d'image parfois interdits, à vos risques.", "Online games: image filters are sometimes forbidden, at your own risk.")}</strong>
            {/if}
          </span>
        </label>

        <label class="field">
          <span class="field__label">{t("Performances à l'écran", "On-screen performance")}</span>
          <select value={boolValue(profile.overlay)} disabled={!tools?.mangohud} onchange={(e) => edit("overlay", fromBool(e.currentTarget.value))}>
            {@render boolOptions(t("Affiché", "Shown"), t("Caché", "Hidden"))}
          </select>
          <span class="field__hint">{tools?.mangohud ? t("Images par seconde, températures (MangoHud).", "Frame rate, temperatures (MangoHud).") : t("MangoHud n'est pas installé.", "MangoHud is not installed.")}</span>
        </label>
      </div>

      <div class="option">
        <span class="label">{t("Option de lancement Steam", "Steam launch option")}</span>
        <div class="option__row">
          <code class="mono">{info.launchOption}</code>
          <button class="btn btn--ghost" onclick={copyOption} aria-label={t("Copier", "Copy")}>
            {#if copied}<Check size={16} />{:else}<Copy size={16} />{/if}
          </button>
        </div>
        <span class="field__hint">
          {game?.launchOptions
            ? t(`Option actuelle de ce jeu : ${game.launchOptions}`, `This game's current option: ${game.launchOptions}`)
            : t("Mise par « Activer », ou à coller dans Propriétés > Options de lancement.", "Set by “Turn on”, or paste it in Properties > Launch options.")}
        </span>
      </div>
    </section>
  </div>
{/if}

{#if colorWarning}
  <GameColorWarning
    game={selected === null ? null : (game?.name ?? "")}
    oncancel={() => {
      if (colorWarning) colorWarning.select.value = colorWarning.previous;
      colorWarning = null;
    }}
    onconfirm={() => {
      if (colorWarning) edit("colorProfile", fromColorValue(colorWarning.value));
      colorWarning = null;
    }}
  />
{/if}

{#if dlssWarning}
  <WarningDialog
    title={t("DLSS : risque de bannissement en ligne", "DLSS: risk of an online ban")}
    confirmLabel={t("J'accepte le risque, activer", "I accept the risk, turn on")}
    oncancel={() => {
      if (dlssWarning) dlssWarning.select.value = dlssWarning.previous;
      dlssWarning = null;
    }}
    onconfirm={() => {
      edit("dlssLatest", true);
      dlssWarning = null;
    }}
  >
    <p>
      {selected === null
        ? t("Pour tous les jeux lancés avec Last1 Panel, jeux en ligne compris :", "For every game launched with Last1 Panel, online games included:")
        : t(`Pour ${game?.name ?? "ce jeu"} :`, `For ${game?.name ?? "this game"}:`)}
      {t(
        "le jeu utilisera une autre version du DLSS que celle qu'il fournit.",
        "the game will use another DLSS version than the one it ships with.",
      )}
    </p>
    <p>
      {t(
        "Certains jeux en ligne n'acceptent que leur propre DLSS : leur anti-triche (Easy Anti-Cheat, BattlEye…) ou leurs conditions d'utilisation peuvent y voir une modification du jeu et suspendre ou bannir le compte. N'activez pas cette option pour un jeu en ligne sans savoir qu'il l'autorise.",
        "Some online games only accept their own DLSS: their anti-cheat (Easy Anti-Cheat, BattlEye…) or terms of use may treat it as a modification of the game and suspend or ban the account. Do not turn this on for an online game unless you know it allows it.",
      )}
    </p>
    <p>
      <strong>
        {t(
          "Vous l'activez sous votre seule responsabilité : Last1 Panel et ses auteurs déclinent toute responsabilité en cas de sanction, de perte de compte ou de problème dans le jeu.",
          "You turn it on at your own risk: Last1 Panel and its authors accept no liability for any sanction, account loss or in-game problem.",
        )}
      </strong>
    </p>
  </WarningDialog>
{/if}

<style>
  .steam {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-link);
    font: inherit;
    text-decoration: underline;
    cursor: pointer;
  }

  .risk {
    display: block;
    color: var(--color-warning);
    font-weight: 600;
  }

  .fg-last {
    display: block;
    margin-top: var(--space-1);
    color: var(--color-text);
  }

  .fg-why {
    display: block;
    margin-top: var(--space-1);
    padding: var(--space-1) var(--space-2);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .layout {
    display: grid;
    grid-template-columns: 17rem minmax(0, 1fr);
    gap: var(--space-4);
    align-items: start;
  }

  .list {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-2);
    padding: var(--space-3);
  }

  .search {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    padding-left: var(--space-2);
    color: var(--color-text-faint);
  }

  .search input {
    flex: 1;
    min-width: 0;
  }

  ul {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 2px;
    max-height: 32rem;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  .item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    width: 100%;
    padding: var(--space-2) var(--space-3);
    border: 1px solid transparent;
    border-radius: var(--radius-sm);
    background: transparent;
    text-align: left;
    cursor: pointer;
  }

  .item:hover {
    background: var(--color-surface-raised);
  }

  .item[aria-current="true"] {
    border-color: var(--color-heading);
    background: var(--color-surface-raised);
  }

  .item__name {
    min-width: 0;
    overflow: hidden;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .item__meta {
    display: flex;
    flex: none;
    gap: var(--space-1);
    color: var(--color-text-faint);
    font-size: var(--text-xs);
  }

  .empty {
    padding: var(--space-3);
  }

  .card {
    display: grid;
    gap: var(--space-5);
    padding: var(--space-5);
  }

  .card__head {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
  }

  h2 {
    font-size: var(--text-lg);
  }

  .grid {
    display: grid;
    align-items: start;
    grid-template-columns: repeat(auto-fill, minmax(15rem, 1fr));
    gap: var(--space-4) var(--space-5);
  }

  .option {
    display: grid;
    gap: var(--space-2);
    padding-top: var(--space-4);
    border-top: 1px solid var(--color-border);
  }

  .option__row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  code {
    padding: var(--space-2) var(--space-3);
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
    background: var(--color-bg);
    color: var(--color-heading);
    user-select: all;
  }
</style>
