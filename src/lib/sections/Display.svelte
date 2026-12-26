<!-- Screens: a drawing of the desk, then the picked one's refresh rate and resolution
     as buttons, the best marked. The rest is folded. A change waits for Apply, then
     for an answer: without one, the screen goes back as it was. The place of a screen and
     the main one can't cost the picture: done on the spot. -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { Mode, Output, OutputChange, Rotation, Vrr } from "$lib/api/types";
  import ScreenMap from "$lib/components/ScreenMap.svelte";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import ApplyBar from "$lib/components/ui/ApplyBar.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Choices from "$lib/components/ui/Choices.svelte";
  import ConfirmDialog from "$lib/components/ui/ConfirmDialog.svelte";
  import Fold from "$lib/components/ui/Fold.svelte";
  import Setting from "$lib/components/ui/Setting.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { num, percent, t } from "$lib/i18n.svelte";
  import { answer, atSize, changes, placeable, placed, rates, rebase, sizeKey, sizes, together } from "$lib/screens";
  import { app } from "$lib/state/app.svelte";
  import { spoken } from "$lib/state/spoken";
  import { onMount, tick } from "svelte";

  /** Resolutions shown before "See all". */
  const FEW = 4;

  let outputs = $state<Output[]>([]);
  let selected = $state("");
  let draft = $state<Output | null>(null);
  let loading = $state(true);
  let applying = $state(false);
  let error = $state<{ title?: string; text: string } | null>(null);
  let allSizes = $state(false);
  /** Seconds to answer for the change on screen. The core counts too, and puts the
   * screens back whatever happens to this window (core/src/screen_trial.rs). */
  let asking = $state<number | null>(null);
  let map = $state<ScreenMap>();

  const features = $derived(app.system?.features ?? null);
  const current = $derived(outputs.find((o) => o.name === selected) ?? null);
  const change = $derived(draft && current ? changes(current, draft) : null);
  const off = $derived(!draft?.enabled || !!features?.readOnly);
  /** The only screen lit: it can't be turned off from here. */
  const last = $derived(!!current?.enabled && outputs.filter((o) => o.enabled).length === 1);
  /** Several with their own picture: one can be the main screen. */
  const several = $derived(outputs.filter(placeable).length > 1);
  /** The main screen the player picked, where games open. Until then, they open where the player is. */
  const main = $derived(outputs.find((o) => o.enabled && o.primary && !o.primaryByDefault));

  const sizeList = $derived(draft ? sizes(draft) : []);
  const sizesShown = $derived(
    allSizes ? sizeList : sizeList.filter((m, i) => i < FEW || (draft?.currentMode && sizeKey(m) === sizeKey(draft.currentMode))),
  );
  const rateList = $derived(draft ? rates(draft) : []);
  /** "165 Hz", or "59.94 Hz" next to a 60. */
  const hertz = (m: Mode) => {
    const twin = rateList.some((r) => r !== m && Math.round(r.refreshMhz / 1000) === Math.round(m.refreshMhz / 1000));
    return `${num(m.refreshMhz / 1000, twin ? 2 : 0)} Hz`;
  };
  const scales = $derived([...new Set([1, 1.25, 1.5, 1.75, 2, draft?.scale ?? 1])].sort((a, b) => a - b));

  async function load() {
    loading = true;
    try {
      outputs = granted = await api.outputs();
      if (!outputs.some((o) => o.name === selected)) selected = outputs.find((o) => o.enabled)?.name ?? outputs[0]?.name ?? "";
      reset();
    } catch (e) {
      error = { text: errorMessage(e) };
    }
    loading = false;
  }

  onMount(() =>
    spoken((again) => {
      error = null;
      // the draft stays: the screens themselves say nothing
      return again && outputs.length > 0 ? undefined : load();
    }),
  );

  const reset = () => {
    draft = current ? structuredClone($state.snapshot(current)) : null;
  };

  function pick(name: string) {
    if (name === selected) return;
    selected = name;
    allSizes = false;
    reset();
  }

  /** The screens as the core last gave them. `outputs` runs ahead of it while a move is sent. */
  let granted: Output[] = [];

  /** Shows these screens. What waits for Apply still waits. */
  function adopt(next: Output[]) {
    const before = current;
    outputs = next;
    if (!current) selected = outputs.find((o) => o.enabled)?.name ?? outputs[0]?.name ?? "";
    if (before && draft && current?.name === before.name) draft = $state.snapshot(rebase(before, draft, current)) as Output;
    else reset();
  }

  /** Places and main screen not sent yet, and the sending under way: one at a time, the
   * last wish wins. */
  let wishes: OutputChange[] = [];
  let sending: Promise<void> | null = null;

  function arrange(wish: OutputChange[]) {
    adopt(placed(outputs, wish));
    wishes = [...wishes, ...wish];
    sending ??= send().finally(() => (sending = null));
  }

  async function send() {
    error = null;
    try {
      while (wishes.length > 0) {
        const wish = together(wishes);
        wishes = [];
        const trial = await api.tryOutputs(wish);
        // moved again meanwhile: what comes back is already old
        granted = trial.outputs;
        if (wishes.length === 0) adopt(granted);
        if (trial.seconds > 0) asking = trial.seconds;
      }
    } catch (e) {
      wishes = [];
      error = { title: t("Réglage refusé", "Setting refused"), text: errorMessage(e) };
      // the desktop doesn't answer at all: back to what it last said, not to what was asked
      adopt((granted = await api.outputs().catch(() => granted)));
    }
  }

  async function makeMain(output: Output) {
    arrange([{ name: output.name, primary: true }]);
    // its button is gone
    await tick();
    map?.focus();
  }

  async function apply() {
    if (!change) return;
    applying = true;
    error = null;
    // a screen moved just before goes first; refused, its message stays
    await sending;
    try {
      const trial = await api.tryOutputs(change ? [$state.snapshot(change)] : []);
      outputs = granted = trial.outputs;
      asking = trial.seconds > 0 ? trial.seconds : null;
    } catch (e) {
      error = { title: t("Réglage refusé", "Setting refused"), text: errorMessage(e) };
      outputs = granted = await api.outputs().catch(() => granted);
    }
    reset();
    applying = false;
  }

  async function reply(keep: boolean) {
    asking = null;
    const end = await answer(keep, api.confirmOutputs, api.outputs);
    if (end.outputs) adopt((granted = end.outputs));
    if (end.refused !== null) error = { text: errorMessage(end.refused) };
  }

  const ROTATIONS = $derived<{ value: Rotation; label: string }[]>([
    { value: "normal", label: t("Paysage", "Landscape") },
    { value: "left", label: t("Portrait", "Portrait") },
    { value: "inverted", label: t("Paysage retourné", "Landscape, flipped") },
    { value: "right", label: t("Portrait retourné", "Portrait, flipped") },
  ]);

  // the NVIDIA panel's options. Wayland has no exclusive fullscreen anymore, a
  // borderless game counts as fullscreen for KWin and Hyprland
  const VRRS = $derived<{ value: Vrr; label: string }[]>([
    { value: "never", label: t("Coupé", "Off") },
    { value: "fullscreen", label: t("Jeux en plein écran", "Fullscreen games") },
    { value: "always", label: t("Partout", "Everywhere") },
  ]);

  /** What the folded settings are on, in a few words. */
  const summary = $derived(
    draft
      ? [
          draft.vrr ? `${app.vrrName} ${draft.vrr === "never" ? t("coupé", "off") : t("en place", "on")}` : "",
          draft.hdr === null ? "" : draft.hdr ? t("HDR allumé", "HDR on") : t("HDR coupé", "HDR off"),
          percent(draft.scale * 100),
        ]
          .filter(Boolean)
          .join(" · ")
      : "",
  );
</script>

<PageHead title={t("Vos écrans", "Your screens")} />

{#if features?.readOnly}
  <Callout kind="warning" title={t("Réglages en lecture seule", "Read-only settings")}>{features.readOnly}</Callout>
{/if}
{#if error}<Callout kind="danger" title={error.title} onclose={() => (error = null)}>{error.text}</Callout>{/if}

{#if loading}
  <p class="muted loading"><Spinner />{t("Lecture des écrans…", "Reading screens…")}</p>
{:else if outputs.length === 0}
  <Callout kind="warning" title={t("Aucun écran à régler", "No screen to set")}>{t("Le bureau n'a donné aucun écran.", "The desktop reported no screen.")}</Callout>
{:else}
  <ScreenMap bind:this={map} {outputs} {selected} movable={!!features && !features.readOnly && !applying && asking === null} onpick={pick} onmove={arrange} />

  {#if draft}
    {@const screen = draft}
    <div class="settings">
      {#if !screen.enabled}
        <Callout icon="ecran" title={t("Cet écran est éteint", "This screen is off")}>
          {#snippet actions()}<button class="btn" disabled={!!features?.readOnly} onclick={() => (screen.enabled = true)}>{t("L'allumer", "Turn it on")}</button>{/snippet}
        </Callout>
      {:else}
        {#if several && current && placeable(current) && features?.primary}
          {@const here = current}
          <Callout
            icon="jeux"
            title={here === main
              ? t("Les jeux Steam et Windows s'ouvrent sur cet écran", "Steam and Windows games open on this screen")
              : main
                ? main.label !== here.label
                  ? t(`Les jeux Steam et Windows s'ouvrent sur ${main.label}`, `Steam and Windows games open on ${main.label}`)
                  : t("Les jeux Steam et Windows s'ouvrent sur l'autre écran, marqué Principal", "Steam and Windows games open on the other screen, marked Main")
                : t("Les jeux s'ouvrent sur l'écran où vous êtes", "Games open on the screen you're on")}
          >
            {#snippet actions()}
              {#if here !== main}<button class="btn" disabled={applying} onclick={() => makeMain(here)}>{t("En faire l'écran principal", "Make it the main screen")}</button>{/if}
            {/snippet}
          </Callout>
        {/if}
        <Setting icon="frequence" label={t("Fréquence", "Refresh rate")} under={rateList.length > 4} hint={t("Plus elle est haute, plus l'image est fluide.", "The higher it is, the smoother the picture.")}>
          <Choices
            label={t("Fréquence", "Refresh rate")}
            most={8}
            disabled={off}
            value={screen.currentMode?.refreshMhz ?? 0}
            options={rateList.map((m, i) => ({ value: m.refreshMhz, label: hertz(m), mark: i === 0 && rateList.length > 1 ? t("la plus fluide", "smoothest") : undefined }))}
            onchoose={(rate) => (screen.currentMode = rateList.find((m) => m.refreshMhz === rate) ?? screen.currentMode)}
          />
        </Setting>
        <Setting icon="ecran" label={t("Définition", "Resolution")} under hint={t("L'image est la plus nette à la définition native de l'écran.", "The picture is sharpest at the screen's native resolution.")}>
          <div class="sizes">
            <Choices
              label={t("Définition", "Resolution")}
              most={Infinity}
              disabled={off}
              value={screen.currentMode ? sizeKey(screen.currentMode) : ""}
              options={sizesShown.map((m) => ({
                value: sizeKey(m),
                label: `${m.width} × ${m.height}`,
                mark: screen.preferredMode && sizeKey(screen.preferredMode) === sizeKey(m) ? t("la plus nette", "sharpest") : undefined,
              }))}
              onchoose={(key) => (screen.currentMode = atSize(screen, key) ?? screen.currentMode)}
            />
            {#if !allSizes && sizesShown.length < sizeList.length}
              <button class="btn btn--ghost" onclick={() => (allSizes = true)}>{t(`Les ${sizeList.length}`, `All ${sizeList.length}`)}</button>
            {/if}
          </div>
        </Setting>
      {/if}

      <Fold rows icon="reglages" title={t("Plus de réglages", "More settings")} words={screen.enabled ? summary : ""}>
        {#if screen.enabled}
          {#if screen.vrr}
            <Setting
              icon="fluide"
              label={app.vrrName}
              hint={screen.vrr === "always"
                ? t("Aussi pour les jeux en fenêtre. Sur certains écrans, le bureau peut scintiller.", "Also for games in a window. On some screens, the desktop may flicker.")
                : t("Jeux en plein écran ou sans bordure : plus de déchirure d'image, sans la latence de la V-Sync.", "Fullscreen or borderless games: no tearing, without V-Sync's latency.")}
            >
              <Choices label={app.vrrName} disabled={off} value={screen.vrr} options={VRRS} onchoose={(vrr) => (screen.vrr = vrr)} />
            </Setting>
          {/if}
          {#if screen.hdr !== null}
            <Setting icon="hdr" label="HDR" hint={t("Les réglages de la page Couleurs ne s'appliquent pas en HDR.", "The Colors page's settings don't apply in HDR.")}>
              <button class="switch" role="switch" aria-checked={screen.hdr} aria-label="HDR" disabled={off} onclick={() => (screen.hdr = !screen.hdr)}></button>
            </Setting>
          {/if}
          <Setting icon="loupe" label={t("Taille de l'affichage", "Display size")}>
            <Choices label={t("Taille de l'affichage", "Display size")} most={6} disabled={off} value={screen.scale} options={scales.map((s) => ({ value: s, label: percent(s * 100) }))} onchoose={(scale) => (screen.scale = scale)} />
          </Setting>
          <Setting icon="relancer" label={t("Sens", "Orientation")}>
            <Choices label={t("Sens", "Orientation")} disabled={off} value={screen.rotation} options={ROTATIONS} onchoose={(rotation) => (screen.rotation = rotation)} />
          </Setting>
          {#if screen.bitDepth !== null && features}
            <Setting icon="couleurs" label={t("Profondeur de couleur", "Color depth")}>
              <Choices
                label={t("Profondeur de couleur", "Color depth")}
                disabled={off}
                value={screen.bitDepth}
                options={features.bitDepths.map((bits) => ({ value: bits, label: bits === 0 ? t("Automatique", "Automatic") : t(`${bits} bits`, `${bits}-bit`) }))}
                onchoose={(bits) => (screen.bitDepth = bits)}
              />
            </Setting>
          {/if}
        {/if}
        <Setting icon="alimentation" label={t("Écran allumé", "Screen on")} hint={t("Éteint ici, il reste branché : le bureau ne s'en sert plus.", "Turned off here, it stays plugged in: the desktop stops using it.")}>
          <button class="switch" role="switch" aria-checked={screen.enabled} aria-label={t("Écran allumé", "Screen on")} disabled={last || !!features?.readOnly} onclick={() => (screen.enabled = !screen.enabled)}></button>
        </Setting>
      </Fold>
    </div>
  {/if}

  <ApplyBar
    shown={change !== null && asking === null}
    busy={applying}
    message={t("Sans réponse ensuite, l'écran revient comme avant.", "Without an answer afterwards, the screen goes back as it was.")}
    oncancel={reset}
    onapply={apply}
  />
{/if}

{#if asking !== null}
  <ConfirmDialog title={t("L'image est bonne ?", "Does it look right?")} seconds={asking} onkeep={() => reply(true)} onrevert={() => reply(false)} />
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .settings {
    display: grid;
    gap: var(--space-2);
  }

  .sizes {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
  }
</style>
