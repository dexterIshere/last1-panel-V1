<!-- One game (or all of them): cover, on or off in a word, its settings as buttons.
     The fine ones are folded. Used at the next launch, by last1-panel-cli. -->
<script lang="ts">
  import type { FrameGenGame, Game, GameProfile, GamesInfo, LowLatency, Output, Toggle } from "$lib/api/types";
  import Cover from "$lib/components/Cover.svelte";
  import GameColorWarning from "$lib/components/colors/GameColorWarning.svelte";
  import Choices from "$lib/components/ui/Choices.svelte";
  import Fold from "$lib/components/ui/Fold.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Menu, { type MenuAction } from "$lib/components/ui/Menu.svelte";
  import Setting from "$lib/components/ui/Setting.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import WarningDialog from "$lib/components/ui/WarningDialog.svelte";
  import { EMPTY, FPS, vrrCap } from "$lib/games";
  import { locale, num, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { onMount, type Snippet } from "svelte";

  let {
    info,
    game,
    screens,
    wrapping,
    saved,
    messages,
    onback,
    onedit,
    onwrap,
  }: {
    info: GamesInfo;
    /** null: all games. */
    game: Game | null;
    screens: Output[];
    wrapping: boolean;
    saved: boolean;
    messages: Snippet;
    onback: () => void;
    onedit: <K extends keyof GameProfile>(key: K, value: GameProfile[K]) => void;
    onwrap: (ids: number[], wrapped: boolean) => void;
  } = $props();

  let backButton: HTMLButtonElement;
  onMount(() => backButton.focus());

  type Pick = { value: string; label: string; mark?: string; quiet?: boolean };

  let copied = $state(false);
  /** Choice waiting for the player to accept its risk. */
  let dlssWarning = $state(false);
  let colorWarning = $state<string | null>(null);

  const all = $derived(info.settings.global);
  /** Settings shown: the ones of all games, or the game's own. */
  const profile = $derived<GameProfile>(game ? (info.settings.perGame[String(game.appId)] ?? EMPTY) : all);
  const tools = $derived(app.system?.tools);

  // what the game will really get: its own choice, otherwise the one of all games
  const wanted = $derived((key: "hdr" | "frameGeneration" | "smoothMotion" | "dlssLatest") => (profile[key] ?? all[key]) === true);
  const colorWanted = $derived(!!(profile.colorProfile ?? all.colorProfile));

  const hdrScreen = $derived(screens.some((s) => s.enabled && s.hdr === true));
  const hdrCapable = $derived(screens.some((s) => s.enabled && s.hdr !== null));
  const cap = $derived(vrrCap(screens));

  // "same as all games" (one game) or "the game decides" (all games)
  const follow = $derived(game ? t("Comme tous", "As all games") : t("Le jeu décide", "Game decides"));

  /** Three states: for all games "no" is the default, one game can also follow
   * "All games". */
  const yesNo = (on: string, off: string): Pick[] =>
    game
      ? [{ value: "inherit", label: follow, quiet: true }, { value: "on", label: on }, { value: "off", label: off }]
      : [{ value: "inherit", label: off, quiet: true }, { value: "on", label: on }];
  // for all games, "no" chosen in an older version reads as the default
  const fromFlag = (flag: boolean | null) => (flag === true ? "on" : flag === null || !game ? "inherit" : "off");
  const toFlag = (value: string) => (value === "inherit" ? null : value === "on");

  // frame rate cap: the useful ones as buttons, every other one in the list
  const capButtons = $derived<Pick[]>([
    { value: "inherit", label: game ? follow : t("Sans limite", "No limit"), quiet: true },
    ...(cap ? [{ value: String(cap), label: String(cap), mark: app.vrrName }] : [{ value: "60", label: "60" }]),
  ]);
  const capNow = $derived(profile.fpsLimit === null || (!game && profile.fpsLimit === 0) ? "inherit" : String(profile.fpsLimit));
  const capOther = $derived(!capButtons.some((pick) => pick.value === capNow));
  const setCap = (value: string) => onedit("fpsLimit", value === "inherit" ? null : Number(value));

  const colorPicks = $derived<Pick[]>([
    { value: "inherit", label: game ? follow : t("De l'écran", "The screen's"), quiet: true },
    ...(game ? [{ value: "screen", label: t("De l'écran", "The screen's") }] : []),
    ...info.colorProfiles.map((color) => ({ value: `=${color.id}`, label: color.name })),
  ]);
  const colorNow = $derived(profile.colorProfile === null || (!game && profile.colorProfile === "") ? "inherit" : profile.colorProfile === "" ? "screen" : `=${profile.colorProfile}`);
  function setColor(value: string) {
    if (value === "inherit") onedit("colorProfile", null);
    else if (value === "screen") onedit("colorProfile", "");
    else colorWarning = value.slice(1);
  }

  // Last1 Panel's frame generation (testers), off unless the tester turns it on
  const frameGen = $derived(info.frameGen);
  /** Last game played with it: this one, or the most recent. */
  const fgLast = $derived.by((): FrameGenGame | null => {
    const games = frameGen?.lastGames ?? [];
    if (game) return games.find((g) => g.game === String(game.appId)) ?? null;
    return games.reduce<FrameGenGame | null>((last, g) => (last === null || g.when > last.when ? g : last), null);
  });

  /** Last game in one sentence: frames added, or why it stayed out of the way. */
  function fgSummary(last: FrameGenGame): string {
    const name = game ? null : (info.games.find((g) => String(g.appId) === last.game)?.name ?? last.game);
    const date = new Date(last.when * 1000).toLocaleString(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
    const head = name ? t(`Dernière partie (${name}, ${date}) : `, `Last game (${name}, ${date}): `) : t(`Dernière partie (${date}) : `, `Last game (${date}): `);
    if (!last.loaded) return head + t("elle ne s'est pas chargée.", "it did not load.");
    if (last.generated !== null && last.generated > 0 && last.presents !== null)
      return head + t(`${num(last.generated)} images ajoutées, ${num(last.presents)} affichées en tout.`, `${num(last.generated)} frames added, ${num(last.presents)} shown in all.`);
    if (last.heldBack || last.generated === 0) return head + t("restée en retrait, aucune image ajoutée.", "held back, no frame added.");
    return head + t("partie en cours, ou arrêtée net.", "game still running, or stopped abruptly.");
  }

  const on = $derived(game ? game.wrapped : info.games.length > 0 && info.games.every((g) => g.wrapped));
  const count = $derived(info.games.filter((g) => g.wrapped).length);
  const word = $derived(
    game
      ? on
        ? t("Réglages actifs", "Settings on")
        : t("Réglages coupés", "Settings off")
      : on
        ? t("Actifs partout", "On everywhere")
        : t(`Actifs sur ${count} jeux`, `On for ${count} games`),
  );

  async function copyOption() {
    await navigator.clipboard.writeText(info.launchOption).catch(() => undefined);
    copied = true;
    setTimeout(() => (copied = false), 1500);
  }

  const rare = $derived<MenuAction[]>([
    { label: t("Copier l'option de lancement", "Copy the launch option"), icon: "copier", run: copyOption },
    ...(game?.wrapped ? [{ label: t("Couper pour ce jeu", "Turn off for this game"), icon: "eteindre" as const, disabled: wrapping, run: () => onwrap([game.appId], false) }] : []),
  ]);
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && !e.defaultPrevented && !dlssWarning && colorWarning === null && onback()} />

<div class="top">
  <button bind:this={backButton} class="btn btn--ghost" onclick={onback}><Icon name="retour" size={18} />{t("Vos jeux", "Your games")}</button>
  <span class="saved" role="status">
    {#if saved}<Icon name="coche" size={18} />{t("Au prochain lancement du jeu", "The next time the game starts")}{/if}
  </span>
</div>

{@render messages()}

{#snippet power()}
  <div class="power">
    <span class="power__word" class:power__word--on={on}>
      <Icon name={on ? "coche" : "attention"} size={20} /><span>{copied ? t("Copiée", "Copied") : word}</span>
    </span>
    {#if !on && info.games.length > 0}
      <button class="btn btn--primary" disabled={wrapping} onclick={() => onwrap(game ? [game.appId] : info.games.map((g) => g.appId), true)}>
        {#if wrapping}<Spinner />{/if}{game ? t("Activer", "Turn on") : t("Activer partout", "Turn on everywhere")}
      </button>
    {/if}
    <Menu label={t("Autres actions", "More actions")} actions={rare} />
  </div>
  {#if !on && info.steamRunning}<p class="label">{t("Steam se ferme quelques secondes, puis se rouvre.", "Steam closes for a few seconds, then reopens.")}</p>{/if}
{/snippet}

<div class="layout" class:layout--one={game}>
  {#if game}
    <aside>
      <Cover appId={game.appId} name={game.name} />
      {@render power()}
    </aside>
  {/if}

  <section>
    <div class="head">
      <h1 class="display-title">{game ? game.name : t("Tous les jeux", "All games")}</h1>
      {#if !game}<div class="head__power">{@render power()}</div>{/if}
    </div>

    <div class="settings">
      <Setting
        icon="performances"
        label={t("Images par seconde", "Frame rate")}
        hint={cap
          ? t(`Le plus que le jeu affichera. ${cap} : 3 de moins que votre écran, pour que ${app.vrrName} reste actif.`, `The most the game will show. ${cap}: 3 below your screen, so ${app.vrrName} stays on.`)
          : t("Le plus que le jeu affichera.", "The most the game will show.")}
      >
        <div class="caps">
          <Choices label={t("Images par seconde", "Frame rate")} options={capButtons} value={capNow} onchoose={setCap} />
          <select class:other={capOther} aria-label={t("Autre limite", "Another limit")} onchange={(e) => setCap(e.currentTarget.value)}>
            <option value="" disabled selected={!capOther}>{t("Autre", "Other")}</option>
            {#if game}<option value="0" selected={capNow === "0"}>{t("Sans limite", "No limit")}</option>{/if}
            {#each FPS as fps (fps)}<option value={String(fps)} selected={capOther && capNow === String(fps)}>{fps}</option>{/each}
          </select>
        </div>
      </Setting>

      <Setting
        icon="latence"
        label={t("Faible latence", "Low latency")}
        hint={app.nvidia
          ? t(
              "Une seule image préparée d'avance : le jeu répond plus vite, avec moins d'images par seconde quand le processeur limite. « Ultra » ajoute NVIDIA Reflex ; inutile pour les jeux qui l'ont déjà.",
              "Only one frame prepared ahead: the game answers faster, with fewer frames when the CPU is the limit. “Ultra” adds NVIDIA Reflex; not needed for games that already have it.",
            )
          : t(
              "Une seule image préparée d'avance : le jeu répond plus vite, avec moins d'images par seconde quand le processeur limite.",
              "Only one frame prepared ahead: the game answers faster, with fewer frames when the CPU is the limit.",
            )}
      >
        <Choices
          label={t("Faible latence", "Low latency")}
          options={[
            { value: "app", label: follow, quiet: true },
            { value: "on", label: t("Activée", "On") },
            ...(app.nvidia ? [{ value: "ultra", label: "Ultra" }] : []),
          ]}
          value={profile.lowLatency}
          onchoose={(value) => onedit("lowLatency", value as LowLatency)}
        />
      </Setting>

      <Setting icon="fluide" label={t("Synchro verticale", "Vertical sync")} hint={t("Évite les images coupées en deux.", "Avoids images cut in half.")}>
        <Choices
          label={t("Synchro verticale", "Vertical sync")}
          options={[
            { value: "app", label: follow, quiet: true },
            { value: "on", label: t("Activée", "On") },
            { value: "off", label: t("Coupée", "Off") },
          ]}
          value={profile.vsync}
          onchoose={(value) => onedit("vsync", value as Toggle)}
        />
      </Setting>

      <Setting
        icon="hdr"
        label="HDR"
        hint={t(
          "« Automatique » : en HDR quand l'écran l'est. Avec Proton 10 ou plus récent (Proton CachyOS, GE-Proton).",
          "“Automatic”: in HDR when the screen is. With Proton 10 or newer (Proton CachyOS, GE-Proton).",
        )}
        warning={wanted("hdr") && !hdrScreen ? hdrMissing : undefined}
      >
        <Choices
          label="HDR"
          options={yesNo(t("Activé", "On"), t("Automatique", "Automatic"))}
          value={fromFlag(profile.hdr)}
          onchoose={(value) => onedit("hdr", toFlag(value))}
        />
      </Setting>

      <Setting
        icon="couleurs"
        label={t("Couleurs", "Colors")}
        hint={t(
          "Un profil de la page Couleurs, dans la fenêtre du jeu seulement (Proton et jeux Vulkan). Touche Arrêt défil : profil coupé ou remis.",
          "A profile from the Colors page, in the game window only (Proton and Vulkan games). Scroll Lock key: profile off or back on.",
        )}
        warning={!info.colorLayer ? colorAbsent : colorWanted ? colorRisk : undefined}
      >
        {#if info.colorProfiles.length === 0 && profile.colorProfile === null}
          <button class="btn" onclick={() => app.open("colors")}>{t("Créer un profil", "Create a profile")}</button>
        {:else}
          <Choices label={t("Couleurs", "Colors")} options={colorPicks} value={colorNow} disabled={!info.colorLayer} most={game ? 3 : 4} onchoose={setColor} />
        {/if}
      </Setting>

      <Setting icon="compteur" label={t("Compteur à l'écran", "On-screen counter")} hint={tools?.mangohud ? t("Images par seconde et températures, par MangoHud.", "Frame rate and temperatures, by MangoHud.") : t("MangoHud n'est pas installé : la page Performances peut le faire.", "MangoHud is not installed: the Performance page can do it.")}>
        <Choices
          label={t("Compteur à l'écran", "On-screen counter")}
          options={yesNo(t("Affiché", "Shown"), t("Caché", "Hidden"))}
          value={fromFlag(profile.overlay)}
          disabled={!tools?.mangohud}
          onchoose={(value) => onedit("overlay", toFlag(value))}
        />
      </Setting>
    </div>

    <Fold icon="reglages" title={t("Réglages fins", "Fine settings")} words={app.nvidia ? t("filtrage, DLSS, lancement", "filtering, DLSS, launch") : t("filtrage, lancement", "filtering, launch")}>
      <div class="fine">
        <Setting icon="tout" label={t("Filtrage anisotrope", "Anisotropic filtering")} hint={t("Des textures plus nettes au loin.", "Sharper textures far away.")}>
          <Choices
            label={t("Filtrage anisotrope", "Anisotropic filtering")}
            options={[
              { value: "inherit", label: follow, quiet: true },
              ...(game ? [{ value: "0", label: t("Le jeu décide", "Game decides") }] : []),
              ...[2, 4, 8, 16].map((level) => ({ value: String(level), label: `${level}×` })),
            ]}
            value={profile.anisotropic === null || (!game && profile.anisotropic === 0) ? "inherit" : String(profile.anisotropic)}
            onchoose={(value) => onedit("anisotropic", value === "inherit" ? null : Number(value))}
          />
        </Setting>

        {#if app.nvidia}
          <Setting
            icon="maj"
            label={t("Dernier DLSS", "Latest DLSS")}
            hint={t("Comme « Remplacement DLSS » de l'application NVIDIA (RTX).", "Like the NVIDIA app's “DLSS Override” (RTX).")}
            warning={wanted("dlssLatest") ? dlssRisk : undefined}
          >
            <Choices
              label={t("Dernier DLSS", "Latest DLSS")}
              options={yesNo(t("Activé", "On"), t("Celui du jeu", "The game's"))}
              value={fromFlag(profile.dlssLatest)}
              onchoose={(value) => (value === "on" ? (dlssWarning = true) : onedit("dlssLatest", toFlag(value)))}
            />
          </Setting>

          <Setting icon="info" label={t("Version du DLSS", "DLSS version")} hint={t("Montrée dans le jeu (Proton CachyOS).", "Shown in the game (Proton CachyOS).")}>
            <Choices
              label={t("Version du DLSS", "DLSS version")}
              options={yesNo(t("Affichée", "Shown"), t("Cachée", "Hidden"))}
              value={fromFlag(profile.dlssIndicator)}
              onchoose={(value) => onedit("dlssIndicator", toFlag(value))}
            />
          </Setting>

          {#if info.smoothMotion}
            <Setting
              icon="fluide"
              label="Smooth Motion"
              hint={t(
                "Images générées par le pilote, dans les jeux où il agit (Vulkan, DirectX, 64 bits). Le relevé de chaque partie dit s'il a agi.",
                "Driver frame generation, in games where it works (Vulkan, DirectX, 64-bit). Each session's report says whether it worked.",
              )}
            >
              <Choices
                label="Smooth Motion"
                options={yesNo(t("Activé", "On"), t("Coupé", "Off"))}
                value={fromFlag(profile.smoothMotion)}
                onchoose={(value) => onedit("smoothMotion", toFlag(value))}
              />
            </Setting>
          {/if}
        {/if}

        {#if frameGen}
          <Setting
            icon="plus"
            label={t("Génération d'images", "Frame generation")}
            tag={t("Essai", "Test")}
            hint={[
              t("Images ajoutées entre celles du jeu, par Last1 Panel. Coupée tant que vous ne l'activez pas.", "Frames added between the game's, by Last1 Panel. Off until you turn it on."),
              wanted("smoothMotion") && app.nvidia && info.smoothMotion ? t("Smooth Motion passe d'abord là où il agit.", "Smooth Motion comes first where it works.") : "",
              fgLast ? fgSummary(fgLast) : t("Pas encore de partie avec elle.", "No game played with it yet."),
              fgLast?.heldBack ?? "",
            ]
              .filter(Boolean)
              .join(" ")}
            warning={!frameGen.installed || wanted("frameGeneration") ? fgState : undefined}
          >
            <Choices
              label={t("Génération d'images", "Frame generation")}
              options={yesNo(t("Activée", "On"), t("Coupée", "Off"))}
              value={fromFlag(profile.frameGeneration)}
              disabled={!frameGen.installed}
              onchoose={(value) => onedit("frameGeneration", toFlag(value))}
            />
          </Setting>
        {/if}

        <div class="option">
          <Icon name="lecture" />
          <div class="option__text">
            <span class="option__title">{t("Option de lancement Steam", "Steam launch option")}</span>
            <code class="mono">{info.launchOption}</code>
            {#if game?.launchOptions && !game.launchOptions.startsWith(info.launchOption)}
              <span class="label">{t("Actuelle", "Current")}</span>
              <code class="mono">{game.launchOptions}</code>
            {/if}
          </div>
          <button class="btn" onclick={copyOption}>
            <Icon name={copied ? "coche" : "copier"} size={18} />{copied ? t("Copiée", "Copied") : t("Copier", "Copy")}
          </button>
        </div>
      </div>
    </Fold>
  </section>
</div>

{#snippet hdrMissing()}
  {hdrCapable ? t("Votre écran n'est pas en HDR.", "Your screen isn't in HDR.") : t("Aucun écran HDR branché.", "No HDR screen plugged in.")}
  {#if hdrCapable}<button class="link" onclick={() => (app.section = "display")}>{t("Le mettre en HDR", "Turn it on")}</button>{/if}
{/snippet}
{#snippet colorAbsent()}{t("Il manque un fichier : réinstallez Last1 Panel.", "A file is missing: reinstall Last1 Panel.")}{/snippet}
{#snippet colorRisk()}{t("Jeux en ligne : filtres parfois interdits, à vos risques.", "Online games: filters are sometimes forbidden, at your own risk.")}{/snippet}
{#snippet dlssRisk()}{t("Jeux en ligne : risque de bannissement, à vos risques.", "Online games: risk of a ban, at your own risk.")}{/snippet}
{#snippet fgState()}
  {#if !frameGen?.installed}
    {t("Absente de cette installation : réinstallez Last1 Panel.", "Missing from this installation: reinstall Last1 Panel.")}
  {:else if frameGen.lsfg}
    {t("Lossless Scaling ajoute déjà des images : celle-ci ne s'applique pas.", "Lossless Scaling already adds frames: this one does not apply.")}
  {:else if frameGen.slowScreen !== null}
    {t(`Votre écran montre ${frameGen.slowScreen} images par seconde : pas de place pour d'autres.`, `Your screen shows ${frameGen.slowScreen} frames a second: no room for more.`)}
  {:else}
    {t("Jeux en ligne : ajout parfois interdit, à vos risques.", "Online games: additions are sometimes forbidden, at your own risk.")}
  {/if}
{/snippet}

{#if dlssWarning}
  <WarningDialog
    title={t("DLSS : risque de bannissement en ligne", "DLSS: risk of an online ban")}
    confirmLabel={t("J'accepte le risque, activer", "I accept the risk, turn on")}
    oncancel={() => (dlssWarning = false)}
    onconfirm={() => {
      dlssWarning = false;
      onedit("dlssLatest", true);
    }}
  >
    <p>
      {game === null
        ? t("Pour tous les jeux lancés avec Last1 Panel, jeux en ligne compris :", "For every game launched with Last1 Panel, online games included:")
        : t(`Pour ${game.name} :`, `For ${game.name}:`)}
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

{#if colorWarning !== null}
  <GameColorWarning
    game={game?.name ?? null}
    oncancel={() => (colorWarning = null)}
    onconfirm={() => {
      onedit("colorProfile", colorWarning);
      colorWarning = null;
    }}
  />
{/if}

<style>
  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: -0.75rem 0 -0.5rem -1rem;
  }

  .saved {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    color: var(--color-volt);
  }

  .layout {
    display: grid;
    align-items: start;
    gap: 2rem;
  }

  .layout--one {
    grid-template-columns: clamp(12rem, 17vw, 14rem) minmax(0, 1fr);
  }

  aside {
    position: sticky;
    top: 1.5rem;
    display: grid;
    gap: var(--space-3);
  }

  .power {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }

  .power__word {
    display: inline-flex;
    flex: 1;
    align-items: center;
    gap: var(--space-2);
    min-height: 2.5rem;
    color: var(--color-warning);
    font-weight: 600;
    white-space: nowrap;
  }

  .power__word--on {
    color: var(--color-volt);
  }

  .power__word span {
    color: var(--color-heading);
  }

  aside .power :global(.btn) {
    flex: 1 0 100%;
    order: 1;
  }

  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
  }

  section {
    display: grid;
    gap: 1.25rem;
    min-width: 0;
  }

  h1 {
    overflow-wrap: anywhere;
  }

  .settings {
    display: grid;
    gap: var(--space-2);
  }

  .caps {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
  }

  .caps select {
    width: 6.75rem;
    min-width: 0;
    border-color: transparent;
    color: var(--color-text-muted);
    cursor: pointer;
  }

  .caps select.other {
    background: var(--color-heading);
    color: var(--color-bg);
    font-weight: 600;
  }

  /* already on a fill: the lines inside have none of their own */
  .fine {
    display: grid;
    margin: 0 -1.125rem;
  }

  .option {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) 0.875rem;
    padding: var(--space-3) var(--space-3) var(--space-3) 1.125rem;
    color: var(--color-heading);
  }

  .option__text {
    display: grid;
    flex: 1 1 12rem;
    min-width: 0;
  }

  .option__title {
    font-size: 0.9375rem;
    font-weight: 600;
  }

  code {
    overflow-wrap: anywhere;
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    user-select: text;
  }
</style>
