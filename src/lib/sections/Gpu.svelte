<!-- Graphics card: five live values, then power and fans. Clocks are folded, with their
     warning. A change waits for Apply, then for an answer: without one, the card goes
     back by itself (LACT does it, even if this window is gone). -->
<script lang="ts">
  import { api, errorMessage } from "$lib/api/ipc";
  import type { FanLimits, GpuDevice, GpuStats, OffsetRange, Tuning } from "$lib/api/types";
  import FanCurve from "$lib/components/FanCurve.svelte";
  import PageHead from "$lib/components/layout/PageHead.svelte";
  import ApplyBar from "$lib/components/ui/ApplyBar.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Choices from "$lib/components/ui/Choices.svelte";
  import ConfirmDialog from "$lib/components/ui/ConfirmDialog.svelte";
  import FactTile from "$lib/components/ui/FactTile.svelte";
  import Fold from "$lib/components/ui/Fold.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Scene from "$lib/components/ui/Scene.svelte";
  import Slider from "$lib/components/ui/Slider.svelte";
  import Spinner from "$lib/components/ui/Spinner.svelte";
  import { differs, draftOf, tuningOf, type FanMode, type GpuDraft } from "$lib/gpu";
  import { num, percent, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { spoken } from "$lib/state/spoken";
  import { repeat } from "$lib/util/timer";
  import { onMount } from "svelte";

  let devices = $state<GpuDevice[]>([]);
  let selected = $state("");
  let stats = $state<GpuStats | null>(null);
  /** What the card has now, and what the page shows. */
  let tuning = $state<Tuning | null>(null);
  let draft = $state<GpuDraft | null>(null);
  let gpuRange = $state<OffsetRange | null>(null);
  let memRange = $state<OffsetRange | null>(null);
  let powerByLaptop = $state(false);
  let fans = $state<FanLimits | null>(null);
  let unavailable = $state<string | null>(null);
  let error = $state<string | null>(null);
  let loading = $state(true);
  let applying = $state(false);
  let enabling = $state(false);
  let confirmSeconds = $state<number | null>(null);

  const device = $derived(devices.find((d) => d.id === selected) ?? null);
  const temperature = $derived(stats ? (stats.temperatures["GPU"] ?? stats.temperatures["edge"] ?? Object.values(stats.temperatures)[0] ?? null) : null);
  const hotspot = $derived(stats?.temperatures["GPU Hotspot"] ?? stats?.temperatures["junction"] ?? null);
  const changed = $derived(tuning !== null && draft !== null && fans !== null && differs(tuning, draft, fans));

  async function load() {
    loading = true;
    unavailable = null;
    try {
      devices = (await api.gpuDevices()).filter((d) => !d.integrated);
      // games GPU first (LACT's id ends with its PCI address)
      const games = app.gamesGpu?.pciSlot.toLowerCase();
      selected = (devices.find((d) => games && d.id.toLowerCase().endsWith(games)) ?? devices[0])?.id ?? "";
      if (selected) await loadDevice(selected);
    } catch (e) {
      unavailable = errorMessage(e);
    }
    loading = false;
  }

  async function loadDevice(id: string) {
    const info = await api.gpuTuning(id);
    selected = id;
    tuning = info.tuning;
    fans = info.fans;
    draft = draftOf(info.tuning, info.fans);
    stats = info.stats;
    gpuRange = info.gpuOffset;
    memRange = info.memOffset;
    powerByLaptop = info.powerByLaptop;
  }

  async function read() {
    const id = selected;
    if (!id || loading || unavailable) return;
    try {
      const fresh = await api.gpuStats(id);
      if (id === selected) stats = fresh;
    } catch {
      // missed a reading, the next one is coming
    }
  }

  onMount(() => {
    const still = spoken(async (again) => {
      if (!again || unavailable || !selected) return load();
      error = null;
      // the draft stays
      fans = (await api.gpuTuning(selected)).fans;
    });
    // the window left open behind a game: a look now and then is enough
    const quiet = repeat(read, { active: 1_000, behind: 5_000 });
    return () => {
      still();
      quiet();
    };
  });

  async function pick(id: string) {
    error = null;
    await loadDevice(id).catch((e) => (error = errorMessage(e)));
  }

  function cancel() {
    if (tuning && fans) draft = draftOf($state.snapshot(tuning) as Tuning, $state.snapshot(fans) as FanLimits);
    error = null;
  }

  async function apply() {
    if (!draft || !selected) return;
    applying = true;
    error = null;
    try {
      confirmSeconds = await api.gpuTry(selected, tuningOf($state.snapshot(draft) as GpuDraft));
    } catch (e) {
      error = errorMessage(e);
    }
    applying = false;
  }

  async function keep() {
    confirmSeconds = null;
    try {
      await api.gpuConfirm(true);
      await loadDevice(selected);
    } catch (e) {
      error = errorMessage(e);
    }
  }

  async function revert() {
    confirmSeconds = null;
    // LACT reverts unconfirmed settings by itself, an error here means it already did
    await api.gpuConfirm(false).catch(() => undefined);
    await loadDevice(selected).catch(() => undefined);
  }

  async function enableLact() {
    enabling = true;
    error = null;
    try {
      await api.enableLact();
      app.system = await api.systemInfo().catch(() => app.system);
      await load();
    } catch (e) {
      error = errorMessage(e);
    }
    enabling = false;
  }

  const watts = (v: number) => `${num(v)} W`;
  const mhz = (v: number) => `${v > 0 ? "+" : ""}${num(v)} MHz`;
  const gib = (bytes: number) => num(bytes / 1024 ** 3, 1);
  const tools = $derived(app.system?.tools);
  /** The service is missing or stopped, and one click fixes it. */
  const canEnable = $derived(!!tools && !tools.lactRunning && (tools.lact || tools.pacman));

  const FANS = $derived<{ value: FanMode; label: string }[]>([
    { value: "auto", label: t("Automatique", "Automatic") },
    { value: "fixed", label: t("Vitesse fixe", "Fixed speed") },
    { value: "curve", label: t("Courbe", "Curve") },
  ]);

  const clocks = $derived(
    !draft || (!draft.gpuOffset && !draft.memOffset)
      ? t("D'origine", "Factory")
      : [draft.gpuOffset ? `${t("puce", "chip")} ${mhz(draft.gpuOffset)}` : "", draft.memOffset ? `${t("mémoire", "memory")} ${mhz(draft.memOffset)}` : ""].filter(Boolean).join(" · "),
  );
</script>

<PageHead title={t("Carte graphique", "Graphics card")}>
  {#if devices.length > 1}
    <Choices label={t("Carte", "Card")} value={selected} options={devices.map((d) => ({ value: d.id, label: d.name, icon: "carte" }))} onchoose={pick} />
  {:else if device}
    <span class="name">{device.name}</span>
  {/if}
</PageHead>

{#if error && !changed}<Callout kind="danger" title={t("Réglage refusé", "Setting refused")} onclose={() => (error = null)}>{error}</Callout>{/if}

{#if loading}
  <p class="muted loading"><Spinner />{t("Lecture de la carte…", "Reading the card…")}</p>
{:else if unavailable && canEnable}
  <section class="hero tile">
    <div>
      <h2>{t("Voyez et réglez votre carte d'ici", "See and set your card from here")}</h2>
      <p>{t("Température, puissance, ventilateurs. Votre mot de passe est demandé une fois.", "Temperature, power, fans. Your password is asked once.")}</p>
      <button class="btn btn--primary btn--lg" onclick={enableLact} disabled={enabling}>
        {#if enabling}<Spinner />{tools?.lact ? t("Un instant…", "One moment…") : t("Installation…", "Installing…")}{:else}{t("Activer", "Turn on")}{/if}
      </button>
    </div>
    <Scene name="card" />
  </section>
{:else if unavailable}
  <Callout kind="warning" title={t("Carte graphique indisponible", "Graphics card unavailable")}>
    {tools?.lact === false ? t("Installez le paquet lact depuis votre système, puis revenez ici.", "Install the lact package from your system, then come back here.") : unavailable}
    {#snippet actions()}<button class="btn" onclick={load}>{t("Réessayer", "Try again")}</button>{/snippet}
  </Callout>
{:else if !device || !draft}
  <Callout icon="carte" title={t("Aucune carte graphique dédiée", "No dedicated graphics card")}>{t("Ce PC n'a que la puce graphique intégrée.", "This PC only has integrated graphics.")}</Callout>
{:else}
  {@const card = draft}
  {#if stats}
    <div class="facts">
      <FactTile icon="temperature" value={temperature !== null ? `${num(temperature)} °C` : "—"} label={t("Température", "Temperature")} detail={hotspot !== null ? t(`${num(hotspot)} °C au plus chaud`, `${num(hotspot)} °C at the hottest`) : ""} />
      <FactTile icon="ventilateur" value={stats.fanPercent !== null ? percent(stats.fanPercent) : "—"} label={t("Ventilateurs", "Fans")} detail={stats.fanRpm !== null ? `${num(stats.fanRpm)} ${t("tr/min", "rpm")}` : ""} />
      <FactTile icon="puissance" value={stats.power !== null ? watts(Math.round(stats.power)) : "—"} label={t("Puissance", "Power")} detail={stats.powerCap !== null ? t(`sur ${watts(Math.round(stats.powerCap))}`, `of ${watts(Math.round(stats.powerCap))}`) : ""} />
      <FactTile icon="frequence" value={stats.gpuClock !== null ? `${num(stats.gpuClock)} MHz` : "—"} label={t("Fréquence", "Clock")} detail={stats.vramClock !== null ? `${t("mémoire", "memory")} ${num(stats.vramClock)} MHz` : ""} />
      <FactTile icon="performances" value={stats.busyPercent !== null ? percent(stats.busyPercent) : "—"} label={t("Charge", "Load")} detail={stats.vramUsed !== null && stats.vramTotal ? `${gib(stats.vramUsed)} / ${gib(stats.vramTotal)} ${t("Go", "GB")}` : ""} />
    </div>
  {/if}

  <div class="settings">
    <section class="line tile">
      <Icon name="puissance" />
      {#if powerByLaptop}
        <p class="set"><strong>{t("Puissance", "Power")}</strong> {t("Votre portable la règle lui-même.", "Your laptop sets it by itself.")}</p>
      {:else if stats?.powerCapMin != null && stats.powerCapMax != null}
        {@const usual = stats.powerCapDefault}
        <Slider
          label={t("Puissance maximale", "Maximum power")}
          value={card.powerCap ?? usual ?? stats.powerCapMax}
          min={Math.round(stats.powerCapMin)}
          max={Math.round(stats.powerCapMax)}
          defaultValue={usual ?? undefined}
          format={watts}
          hint={t("Plus bas : carte plus fraîche et plus silencieuse, un peu moins rapide.", "Lower: cooler, quieter card, slightly slower.")}
          oninput={(v) => (card.powerCap = v === usual ? null : v)}
        />
      {:else}
        <p class="set"><strong>{t("Puissance", "Power")}</strong> {t("Pas réglable sur cette carte.", "Can't be set on this card.")}</p>
      {/if}
    </section>

    <section class="line tile">
      <Icon name="ventilateur" />
      {#if fans?.unavailable}
        <p class="set"><strong>{t("Ventilateurs", "Fans")}</strong> {t("Automatique", "Automatic")} · {fans.unavailable}</p>
      {:else if fans}<div class="fans">
        <div class="fans__head">
          <strong>{t("Ventilateurs", "Fans")}</strong>
          <Choices label={t("Ventilateurs", "Fans")} value={card.mode} options={FANS} onchoose={(mode) => (card.mode = mode)} />
        </div>
        {#if card.mode === "fixed"}
          <Slider label={t("Vitesse", "Speed")} bind:value={card.percent} min={fans.minPercent} max={100} format={percent} />
        {:else if card.mode === "curve"}
          <FanCurve bind:points={card.points} limits={fans} current={temperature} />
        {/if}
      </div>{/if}
    </section>

    {#if gpuRange || memRange}
      <Fold icon="frequence" title={t("Fréquences", "Clocks")} words={clocks}>
        <p class="caution">
          <Icon name="attention" size={20} />
          {t("Trop haut, la carte devient instable : montez par petits pas, un jeu à chaque fois.", "Too high, the card becomes unstable: go up in small steps, one game each time.")}
        </p>
        {#if gpuRange}
          <Slider label={t("Puce graphique", "Graphics chip")} value={card.gpuOffset ?? 0} min={gpuRange.min} max={gpuRange.max} step={5} defaultValue={0} format={mhz} oninput={(v) => (card.gpuOffset = v || null)} />
        {/if}
        {#if memRange}
          <Slider label={t("Mémoire", "Memory")} value={card.memOffset ?? 0} min={memRange.min} max={memRange.max} step={10} defaultValue={0} format={mhz} oninput={(v) => (card.memOffset = v || null)} />
        {/if}
      </Fold>
    {:else if app.amd}
      <Fold icon="frequence" title={t("Fréquences", "Clocks")} words={t("D'origine", "Factory")}>
        <p class="muted">{t("Celles des cartes AMD se règlent dans LACT pour l'instant.", "Those of AMD cards are set in LACT for now.")}</p>
      </Fold>
    {/if}
  </div>

  <ApplyBar
    shown={changed && confirmSeconds === null}
    busy={applying}
    message={t("Sans réponse ensuite, la carte revient comme avant.", "Without an answer afterwards, the card goes back as it was.")}
    {error}
    oncancel={cancel}
    onapply={apply}
  />
{/if}

{#if confirmSeconds !== null}
  <ConfirmDialog title={t("Garder ces réglages ?", "Keep these settings?")} seconds={confirmSeconds} onkeep={keep} onrevert={revert} />
{/if}

<style>
  .loading {
    display: flex;
    align-items: center;
    gap: var(--space-3);
  }

  .name {
    color: var(--color-text-muted);
    font-size: 0.9375rem;
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(5, minmax(0, 1fr));
    gap: var(--space-3);
  }

  @media (max-width: 1100px) {
    .facts {
      grid-template-columns: repeat(auto-fit, minmax(12rem, 1fr));
    }
  }

  .settings {
    display: grid;
    gap: var(--space-2);
  }

  .line {
    display: grid;
    grid-template-columns: 1.5rem minmax(0, 1fr);
    gap: 0.875rem;
    padding: var(--space-3) 1.125rem;
    color: var(--color-heading);
  }

  .line > :global(.icon) {
    margin-top: var(--space-2);
  }

  /* a line without a control: its text level with the icon */
  .set {
    margin-block: var(--space-2);
    line-height: 1.5rem;
    color: var(--color-text-muted);
  }

  .line strong {
    margin-right: var(--space-3);
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .fans {
    display: grid;
    gap: var(--space-3);
  }

  .fans__head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .caution {
    display: flex;
    gap: var(--space-2);
    color: var(--color-warning);
  }

  .hero {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 2rem;
    padding: 2rem;
  }

  .hero div {
    display: grid;
    justify-items: start;
    gap: var(--space-5);
    font-size: var(--text-lg);
  }

  .hero h2 {
    max-width: 14em;
    font-size: var(--text-2xl);
  }
</style>
