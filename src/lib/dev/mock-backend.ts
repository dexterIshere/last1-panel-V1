// fake PC for `vite dev` outside Tauri, so the UI can be built and tested in a
// browser. Never shipped in release builds.
//
// URL params:
//   ?bureau=plasma        KDE Plasma (live colors), Hyprland otherwise
//   ?carte=amd            AMD card (no vibrance, no DLSS)
//   ?reprise=refusee      Hyprland refused the desktop we carried over
//   ?lecture=1            desktop settings that can only be read
//   ?ventilateurs=non     fans the card runs by itself
//   ?lact=arrete          LACT installed but stopped
//   ?lact=absent          LACT not installed
//   ?steam=ouvert         Steam running (launch options locked)
//   ?page=display|mouse|gpu|games|perf   page shown at startup
//   ?lang=en              english system
//   ?maj=1                newer version on last1.fun
//   ?nouveautes=1         release notes after an update
//   ?ratbag=absent|vide   libratbag not installed, or no gaming mouse
//   ?jeux=0|60            empty library, or a big one
//   ?essai=tard           screens already back when the player says Keep
//   ?ecrans=portrait      a DELL turned on its side, a P2710S on its right
//   ?ecrans=trois|quatre|eteint|un   more screens, one that's off, only one
//   ?ecrans=refus         the core refuses to move screens

import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type {
  ColorAdjust,
  ColorProfile,
  Game,
  GameProfile,
  GamingMouse,
  GamesSettings,
  Output,
  OutputChange,
  SystemInfo,
  Tuning,
} from "$lib/api/types";
import { placeable, places, tidied, tidy } from "$lib/screens";
import { app, type Section } from "$lib/state/app.svelte";

/** A made-up picture: a sky, a sun, hills. Always the same one for a number. */
function drawing(seed: number, width: number, height: number): string {
  const hue = (seed * 47) % 360;
  const at = (n: number) => ((seed * (n + 3) * 7919) % 1000) / 1000;
  const hill = (y: number, light: number) =>
    `<path d="M0 ${height} L0 ${height * y} L${width * at(1)} ${height * (y - 0.14 - at(light) * 0.1)} L${width * (0.55 + at(2) * 0.3)} ${height * (y + 0.05)} L${width} ${height * (y - 0.1)} L${width} ${height} Z" fill="hsl(${hue + light} 45% ${light}%)"/>`;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"><rect width="100%" height="100%" fill="hsl(${hue} 55% 38%)"/><circle cx="${width * (0.25 + at(4) * 0.5)}" cy="${height * (0.2 + at(5) * 0.15)}" r="${width * 0.13}" fill="hsl(${hue + 40} 90% 72%)"/>${hill(0.55, 28)}${hill(0.72, 18)}${hill(0.88, 10)}</svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export function installMockBackend(): void {
  const params = new URLSearchParams(window.location.search);
  const plasma = params.get("bureau") === "plasma";
  const amd = params.get("carte") === "amd";
  const laptop = params.get("carte") === "portable";
  let lactRunning = !["arrete", "absent"].includes(params.get("lact") ?? "");
  const steamRunning = params.get("steam") === "ouvert";
  const page = params.get("page");
  if (page && ["colors", "display", "mouse", "gpu", "games", "clips", "perf"].includes(page)) app.section = page as Section;

  const system: SystemInfo = {
    version: "0.1.0",
    lang: params.get("lang") === "en" ? "en" : "fr",
    desktop: plasma ? "plasma" : "hyprland",
    features: plasma
      ? { primary: true, bitDepths: [0, 8, 10], liveColor: true, readOnly: null }
      : { primary: true, bitDepths: [8, 10], liveColor: false, readOnly: null },
    // ?gpus=hybride: Ryzen laptop (Vega iGPU) + GTX 1650
    gpus: params.get("gpus") === "hybride" ? [
      { card: "card0", pciSlot: "0000:05:00.0", vendor: "amd", name: "Radeon Vega Series / Radeon Vega Mobile Series", driver: "amdgpu", driverVersion: null, bootVga: true, integrated: true, games: false },
      { card: "card1", pciSlot: "0000:01:00.0", vendor: "nvidia", name: "GeForce GTX 1650 Mobile / Max-Q", driver: "nvidia", driverVersion: "615.78.08", bootVga: false, integrated: false, games: true },
    ] : [
      amd
        ? { card: "card1", pciSlot: "0000:03:00.0", vendor: "amd", name: "Radeon RX 7800 XT", driver: "amdgpu", driverVersion: null, bootVga: true, integrated: false, games: true }
        : { card: "card1", pciSlot: "0000:01:00.0", vendor: "nvidia", name: "GeForce RTX 4070", driver: "nvidia", driverVersion: "595.58.03", bootVga: true, integrated: false, games: true },
    ],
    tools: { nvibrant: !amd, lact: params.get("lact") !== "absent", lactRunning, pacman: true, mangohud: true, dlssSwapper: true, steam: true },
  };

  const mode = (width: number, height: number, hz: number) => ({ width, height, refreshMhz: Math.round(hz * 1000) });
  let outputs: Output[] = [
    {
      name: "DP-1",
      label: "AW2723DF",
      enabled: true,
      primary: true,
      primaryByDefault: true,
      mirrorOf: null,
      modes: [mode(2560, 1440, 280), mode(2560, 1440, 240), mode(2560, 1440, 165), mode(2560, 1440, 144), mode(2560, 1440, 59.951), mode(1920, 1080, 240), mode(1920, 1080, 60), mode(1280, 720, 60)],
      currentMode: mode(2560, 1440, 165),
      preferredMode: mode(2560, 1440, 280),
      position: { x: 0, y: 0 },
      scale: 1,
      rotation: "normal",
      vrr: "fullscreen",
      hdr: false,
      bitDepth: plasma ? 0 : 8,
      iccProfile: "",
    },
    {
      name: "HDMI-A-1",
      label: "LG TV SSCR2",
      enabled: true,
      primary: false,
      primaryByDefault: false,
      mirrorOf: null,
      modes: [mode(3840, 2160, 120), mode(3840, 2160, 60), mode(3840, 2160, 59.94), mode(1920, 1080, 120), mode(1920, 1080, 60)],
      currentMode: mode(3840, 2160, 60),
      preferredMode: mode(3840, 2160, 60),
      position: { x: 2560, y: 0 },
      scale: 2,
      rotation: "normal",
      vrr: "never",
      hdr: true,
      bitDepth: plasma ? 10 : 10,
      iccProfile: "",
    },
  ];
  const desk = params.get("ecrans");
  if (desk) {
    const like = (over: Partial<Output>): Output => ({ ...structuredClone(outputs[0]), primary: false, primaryByDefault: false, ...over });
    const p2710s = like({
      name: "DP-2",
      label: "P2710S",
      modes: [2560, 1920, 1680, 1600].flatMap((w, i) => [240, 165, 144, 120, 60].map((hz) => mode(w, [1440, 1080, 1050, 900][i], hz))),
      currentMode: mode(2560, 1440, 240),
      preferredMode: mode(2560, 1440, 240),
      position: { x: 1080, y: 0 },
    });
    const dell = like({
      name: "DP-1",
      label: "DELL P2422H",
      primary: true,
      primaryByDefault: true,
      mirrorOf: null,
      modes: [mode(1920, 1080, 60), mode(1920, 1080, 50), mode(1280, 720, 60)],
      currentMode: mode(1920, 1080, 60),
      preferredMode: mode(1920, 1080, 60),
      rotation: "left",
      vrr: null,
      hdr: null,
    });
    const tv = { ...outputs[1], position: { x: 3640, y: 0 } };
    const laptop = like({ name: "eDP-1", label: "NE156QHM", scale: 1.25, currentMode: mode(1920, 1080, 60), position: { x: 1080, y: 1440 } });
    outputs =
      desk === "un" ? [p2710s] : desk === "trois" ? [dell, p2710s, tv] : desk === "quatre" ? [dell, p2710s, tv, laptop] : desk === "eteint" ? [dell, p2710s, { ...tv, enabled: false }] : desk === "double" ? [dell, p2710s, { ...tv, mirrorOf: "DP-2", position: p2710s.position }] : [dell, p2710s];
  }

  /** The main screen the player picked, by name. Off, another one stands in for it. */
  let main = outputs.find((o) => o.primary)?.name ?? "";
  /** ?principal=choisi: the player picked it already. */
  let picked = params.get("principal") === "choisi";
  const settle = (list: Output[]): Output[] => {
    const lit = list.filter(placeable);
    const on = lit.find((o) => o.name === main) ?? lit[0];
    const { screens } = places(lit);
    const stand = tidied(screens) ? screens : tidy(screens);
    const [left, top] = [Math.min(...stand.map((p) => p.x)), Math.min(...stand.map((p) => p.y))];
    return list.map((o) => {
      const place = stand.find((p) => p.name === o.name);
      return { ...o, primary: lit.length > 1 && o === on, primaryByDefault: lit.length > 1 && o === on && !picked, position: place ? { x: place.x - left, y: place.y - top } : o.position };
    });
  };

  outputs = settle(outputs);

  /** Language the core was told (set_language). */
  let coreLang: string = params.get("lang") ?? "fr";
  /** A screen change waiting for its answer (core/src/screen_trial.rs). */
  let trial: { before: Output[]; timer: ReturnType<typeof setTimeout> } | null = null;
  const TRIAL_SECONDS = 15;
  const lateTrial = params.get("essai") === "tard";
  /** A sentence of the core, in the language it was told. */
  const say = (fr: string, english: string) => (coreLang === "en" ? english : fr);

  const neutral = { brightness: 50, contrast: 50, gamma: 1 };
  const colors: Record<string, { adjust: ColorAdjust; vibrance: number }> = Object.fromEntries(
    outputs.map((o) => [o.name, { adjust: { red: { ...neutral }, green: { ...neutral }, blue: { ...neutral } }, vibrance: 50 }]),
  );

  let tuning: Tuning = { powerCap: null, fans: { mode: "auto" }, gpuOffset: null, memOffset: null };
  let pending: Tuning | null = null;

  const profile = (p: Partial<GameProfile>): GameProfile => ({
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
    ...p,
  });
  const guide = (b: number, c: number, g: number) => ({ brightness: b, contrast: c, gamma: g });
  let tray = true;
  let lowLatencyForced = true;
  const perfFixed = new Set<string>();
  const pointer = { mice: ["Logitech G502 HERO Gaming Mouse"], acceleration: true, speed: 0, unavailable: null };
  let ratbagInstalled = params.get("ratbag") !== "absent";
  const dpiChoices = Array.from({ length: 512 }, (_, i) => 50 + i * 50);
  const gamingMice: GamingMouse[] = params.get("ratbag") === "vide" ? [] : [
    {
      id: "/org/freedesktop/ratbag1/device/hidraw3",
      name: "Logitech G502 HERO Gaming Mouse",
      profile: "/org/freedesktop/ratbag1/profile/hidraw3/p0",
      stages: [400, 800, 1600, 3200, 6400].map((dpi, i) => ({ id: `/org/freedesktop/ratbag1/resolution/hidraw3/p0/r${i}`, dpi, active: i === 1 })),
      dpiChoices,
      rate: 500,
      rateChoices: [125, 250, 500, 1000],
    },
  ];
  let shadersFast = false;
  let newsDismissed = false;
  // ?clips=absent: gpu-screen-recorder not installed
  const clipsState = {
    installed: params.get("clips") !== "absent",
    hotkeys: params.get("clips") !== "absent",
    enabled: true,
    // ?clips=vice: Vice handles clips
    vice: params.get("clips") === "vice",
    folder: "/home/joueur/Vidéos/Last1 Panel",
    clips: [
      { name: "ARC Raiders 2026-10-21 21-30-05", path: "/home/joueur/Vidéos/Last1 Panel/ARC Raiders 2026-10-21 21-30-05.mp4", size: 48_200_000, modified: 1792617005 },
      { name: "ARC Raiders 2026-10-21 20-58-41", path: "/home/joueur/Vidéos/Last1 Panel/ARC Raiders 2026-10-21 20-58-41.mp4", size: 51_700_000, modified: 1792615121 },
      { name: "DayZ 2026-10-20 23-12-09", path: "/home/joueur/Vidéos/Last1 Panel/DayZ 2026-10-20 23-12-09.mp4", size: 412_000_000, modified: 1792537929 },
      { name: "Cyberpunk 2077 2026-10-18 22-47-30", path: "/home/joueur/Vidéos/Last1 Panel/Cyberpunk 2077 2026-10-18 22-47-30.mp4", size: 1_320_000_000, modified: 1792363650 },
      { name: "2026-10-18 21-04-11", path: "/home/joueur/Vidéos/Last1 Panel/2026-10-18 21-04-11.mp4", size: 39_000_000, modified: 1792357451 },
    ],
  };
  // ?clips=vide: on, no video yet
  if (params.get("clips") === "vide") clipsState.clips = [];
  // ?shaders=1: Steam compiles Cyberpunk 2077 shaders (90 s)
  const shadersStart = Date.now();
  let colorProfiles: ColorProfile[] = [
    { id: "p1", name: "Arc Raiders", color: { red: guide(52, 47, 1.47), green: guide(52, 47, 1.47), blue: guide(62, 72, 1.65) }, vibrance: 50 },
  ];
  let gameSettings: GamesSettings = {
    global: profile({ lowLatency: "on" }),
    perGame: { "1091500": profile({ dlssLatest: true, fpsLimit: 117 }) },
  };
  const games: Game[] = [
    { appId: 1091500, name: "Cyberpunk 2077", installDir: "/mnt/windows-d/SteamLibrary/steamapps/common/Cyberpunk 2077", launchOptions: "$(last1-panel-cli run) %command%", wrapped: true },
    { appId: 570, name: "Dota 2", installDir: "~/.local/share/Steam/steamapps/common/dota 2 beta", launchOptions: "", wrapped: false },
    { appId: 1245620, name: "ELDEN RING", installDir: "/mnt/windows-d/SteamLibrary/steamapps/common/ELDEN RING", launchOptions: "PROTON_LOG=1 %command%", wrapped: false },
    { appId: 2694490, name: "Path of Exile 2", installDir: "", launchOptions: "", wrapped: false },
    { appId: 553850, name: "HELLDIVERS 2", installDir: "", launchOptions: "", wrapped: false },
    { appId: 1172470, name: "Apex Legends", installDir: "", launchOptions: "", wrapped: false },
  ];

  // more of them, already on: the covers fill the window like a real library
  const more = ["Hades II", "Baldur's Gate 3", "Satisfactory", "Deep Rock Galactic", "Stardew Valley", "Factorio", "Balatro"];
  for (const [i, name] of more.entries()) games.push({ appId: 9000 + i, name, installDir: "", launchOptions: "$(last1-panel-cli run) %command%", wrapped: true });
  // ?noms=longs: names that are hard to fit on a cover of ours
  if (params.get("noms") === "longs")
    for (const [i, name] of ["Counter-Strike 2", "Warhammer 40,000: Darktide", "PLAYERUNKNOWN'S BATTLEGROUNDS", "黑神话：悟空", "ファイナルファンタジーXVI", "鬼武者 Way of the Sword", "S.T.A.L.K.E.R. 2: Heart of Chornobyl", "Ведьмак 3: Дикая Охота"].entries())
      games.unshift({ appId: 21_000 + i, name, installDir: "", launchOptions: "$(last1-panel-cli run) %command%", wrapped: true });
  const wantedGames = params.get("jeux");
  if (wantedGames !== null) {
    games.length = Math.min(games.length, Number(wantedGames));
    while (games.length < Number(wantedGames)) games.push({ appId: 20_000 + games.length, name: `Jeu ${games.length + 1}`, installDir: "", launchOptions: "$(last1-panel-cli run) %command%", wrapped: true });
  }
  if (params.get("actifs") === "1") for (const game of games) game.wrapped = true;

  const stats = () => {
    const t = Date.now() / 1000;
    const load = 80 + Math.sin(t / 3) * 15;
    return amd
      ? {
          temperatures: { edge: 61 + Math.sin(t / 5) * 2, junction: 78 + Math.sin(t / 4) * 3, mem: 70 },
          fanPercent: 41,
          fanRpm: 1380,
          fanAuto: tuning.fans.mode === "auto",
          power: 210 + Math.sin(t) * 20,
          powerCap: tuning.powerCap ?? 263,
          powerCapMin: 223,
          powerCapMax: 280,
          powerCapDefault: 263,
          gpuClock: 2410,
          vramClock: 2425,
          vramUsed: 7.1 * 1024 ** 3,
          vramTotal: 16 * 1024 ** 3,
          busyPercent: Math.round(load),
        }
      : {
          temperatures: { GPU: 63 + Math.sin(t / 5) * 2, "GPU Hotspot": 75 + Math.sin(t / 4) * 3 },
          fanPercent: tuning.fans.mode === "fixed" ? tuning.fans.percent : 45,
          fanRpm: 1450,
          fanAuto: tuning.fans.mode === "auto",
          power: 165 + Math.sin(t) * 18,
          powerCap: tuning.powerCap ?? 200,
          powerCapMin: 100,
          powerCapMax: 220,
          powerCapDefault: 200,
          gpuClock: 2715,
          vramClock: 10501,
          vramUsed: 5.4 * 1024 ** 3,
          vramTotal: 12 * 1024 ** 3,
          busyPercent: Math.round(load),
        };
  };

  const applyChange = (c: OutputChange) => {
    outputs = outputs.map((o) =>
      o.name !== c.name
        ? o
        : {
            ...o,
            enabled: c.enabled ?? o.enabled,
            currentMode: c.mode ?? o.currentMode,
            position: c.position ?? o.position,
            scale: c.scale ?? o.scale,
            rotation: c.rotation ?? o.rotation,
            vrr: c.vrr ?? o.vrr,
            hdr: c.hdr ?? o.hdr,
            bitDepth: c.bitDepth ?? o.bitDepth,
          },
    );
  };

  const commands: Record<string, (args: Record<string, unknown>) => unknown> = {
    system_info: () => ({ ...system, features: system.features && { ...system.features, readOnly: params.get("lecture") ? say("Ce bureau est réglé par votre administrateur.", "This desktop is set by your administrator.") : null } }),
    set_language: (args) => void (coreLang = args.lang as string),
    outputs: () => outputs,
    try_outputs: async (args) => {
      await wait(500);
      clearTimeout(trial?.timer);
      const before = trial?.before ?? structuredClone(outputs);
      const text = JSON.stringify(outputs);
      const changes = args.changes as OutputChange[];
      // only places and the main screen: nothing to lose the picture for, kept at once
      const safe = changes.every((c) => Object.keys(c).every((key) => ["name", "position", "primary"].includes(key)));
      if (safe && desk === "refus") throw say("Le bureau n'a pas voulu ranger les écrans ainsi. Rien n'a changé.", "The desktop wouldn't arrange the screens this way. Nothing changed.");
      if (changes.some((c) => c.primary && !(c.enabled ?? outputs.find((o) => o.name === c.name)?.enabled)))
        throw say("Cet écran est éteint : allumez-le pour en faire l'écran principal.", "This screen is off: turn it on to make it the main one.");
      changes.forEach(applyChange);
      main = changes.find((c) => c.primary)?.name ?? main;
      picked ||= changes.some((c) => c.primary);
      outputs = settle(outputs);
      if (safe && !trial) return { outputs, seconds: 0 };
      const changed = JSON.stringify(outputs) !== text;
      // the core leaves the window 5 s more to answer first
      const timer = setTimeout(() => ((outputs = before), (trial = null)), lateTrial ? 1_000 : (TRIAL_SECONDS + 5) * 1_000);
      trial = { before, timer };
      return { outputs, seconds: changed ? TRIAL_SECONDS : 0 };
    },
    confirm_outputs: async (args) => {
      await wait(400);
      if (!trial) {
        if (args.keep) throw say("Trop tard : l'écran est revenu à son réglage d'avant. Refaites le changement pour le garder.", "Too late: the screen went back to its previous setting. Make the change again to keep it.");
        return outputs;
      }
      clearTimeout(trial.timer);
      if (!args.keep) {
        outputs = trial.before;
        main = outputs.find((o) => o.primary)?.name ?? main;
        picked = outputs.some((o) => o.primary && !o.primaryByDefault);
      }
      trial = null;
      return outputs;
    },
    color_state: (args) => {
      const name = args.output as string;
      const screen = outputs.find((o) => o.name === name);
      return {
        output: name,
        adjust: colors[name].adjust,
        vibrance: colors[name].vibrance,
        vibranceUnavailable: amd ? say("Vibrance : cartes NVIDIA seulement, Wayland ne la permet pas aux autres.", "Vibrance: NVIDIA cards only, Wayland doesn't allow it for others.") : null,
        colorUnavailable: screen?.hdr
          ? say("Écran en HDR : luminosité, contraste et gamma ne s'appliquent qu'en SDR. Coupez le HDR dans la page Écran.", "Screen in HDR mode: brightness, contrast and gamma only apply in SDR. Turn HDR off on the Screen page.")
          : null,
        replacedProfile: null,
      };
    },
    set_color: async (args) => {
      await wait(plasma ? 60 : 700);
      colors[args.output as string].adjust = args.adjust as ColorAdjust;
    },
    set_vibrance: async (args) => {
      await wait(300);
      colors[args.output as string].vibrance = args.percent as number;
    },
    gpu_devices: () => {
      if (!lactRunning) throw "Le service LACT ne tourne pas (paquet lact, service lactd).";
      return [
        amd
          ? { id: "1002:747E-1DA2:E453-0000:03:00.0", name: "Radeon RX 7800 XT", integrated: false, pciSlot: "0000:03:00.0" }
          : { id: "10DE:2786-1458:4111-0000:01:00.0", name: "GeForce RTX 4070", integrated: false, pciSlot: "0000:01:00.0" },
      ];
    },
    gpu_stats: () => stats(),
    gpu_tuning: () => ({
      tuning,
      powerByLaptop: laptop,
      gpuOffset: amd ? null : { current: tuning.gpuOffset ?? 0, min: -1000, max: 1000 },
      memOffset: amd ? null : { current: tuning.memOffset ?? 0, min: -2000, max: 3000 },
      // RX 7000: its own five points; GeForce: 30 % at least
      fans: {
        unavailable: params.get("ventilateurs") === "non" ? say("Cette carte règle ses ventilateurs elle-même.", "This card controls its own fans.") : null,
        minPercent: amd ? 35 : 30,
        minTemperature: amd ? 25 : 0,
        maxTemperature: 100,
        minPoints: amd ? 5 : 2,
        maxPoints: amd ? 5 : 10,
        curve: [[30, amd ? 35 : 30], [50, 35], [65, 55], [75, 75], [85, 100]],
      },
      stats: stats(),
    }),
    gpu_try: async (args) => {
      await wait(300);
      pending = structuredClone(args.tuning as Tuning);
      // the core straightens a curve that slows down as it heats up (lact.rs, FanLimits::fit)
      if (pending.fans.mode === "fixed") pending.fans.percent = Math.max(amd ? 35 : 30, pending.fans.percent);
      if (pending.fans.mode === "curve") pending.fans.points.forEach((p, i, all) => (p[1] = Math.max(amd ? 35 : 30, p[1], all[i - 1]?.[1] ?? 0)));
      return 5;
    },
    gpu_confirm: (args) => {
      if (args.keep && pending) tuning = pending;
      pending = null;
    },
    update_available: () => (params.get("maj") ? "0.1.0.r12" : null),
    install_update: async () => {
      await wait(1500);
      window.location.reload();
    },
    quit: async () => {
      window.location.reload();
    },
    shader_precache: () => {
      const elapsed = (Date.now() - shadersStart) / 1000;
      if (!params.get("shaders") || elapsed > 90) return null;
      // six cores busy = 600 hundredths of a second per second
      const alive = {
        processes: 7,
        cpuTicks: Math.round(elapsed * 600),
        runningSecs: Math.round(3120 + elapsed),
        threads: shadersFast ? 16 : 2,
        cores: 16,
        restartToSpeedUp: !shadersFast,
      };
      if (elapsed < 6) return { game: "Cyberpunk 2077", done: null, total: null, readable: true, ...alive };
      return {
        game: "Cyberpunk 2077",
        done: Math.min(10_000, Math.round((elapsed - 6) * 120)),
        total: 10_000,
        readable: true,
        ...alive,
      };
    },
    news: () =>
      params.get("nouveautes") && !newsDismissed
        ? { version: "0.1.0.r95", notes: ["Votre carte graphique se libère d'un clic.", "Les portables Razer refroidissent pendant les jeux.", "La courbe de chaque partie, dans Performances."] }
        : null,
    dismiss_news: () => {
      newsDismissed = true;
    },
    clips_state: async () => {
      await wait(200);
      return structuredClone(clipsState);
    },
    set_clips: (args) => {
      clipsState.enabled = args.enabled as boolean;
    },
    install_clips: async () => {
      await wait(1500);
      clipsState.installed = true;
      clipsState.hotkeys = true;
    },
    open_clip: () => undefined,
    open_vice: () => undefined,
    delete_clip: (args) => {
      clipsState.clips = clipsState.clips.filter((c) => c.path !== args.path);
    },
    mouse_state: async () => {
      await wait(250);
      return { pointer: structuredClone(pointer), ratbag: { installed: ratbagInstalled, mice: structuredClone(ratbagInstalled ? gamingMice : []) } };
    },
    set_pointer: async (args) => {
      await wait(150);
      pointer.acceleration = args.acceleration as boolean;
      pointer.speed = args.speed as number;
    },
    set_mouse_hardware: async (args) => {
      await wait(700);
      const mouse = gamingMice.find((m) => m.id === args.id)!;
      const dpis = args.dpis as number[];
      mouse.stages = mouse.stages.map((stage, i) => ({ ...stage, dpi: dpis[i], active: i === args.active }));
      mouse.rate = args.rate as number | null;
    },
    install_ratbag: async () => {
      await wait(1500);
      ratbagInstalled = true;
    },
    speed_up_shaders: async () => {
      await wait(2500);
      shadersFast = true;
    },
    enable_lact: async () => {
      await wait(1200);
      lactRunning = true;
      system.tools.lact = true;
      system.tools.lactRunning = true;
    },
    game_cover: async (args) => {
      await wait(40);
      const id = args.appId as number;
      // three games without a picture in Steam's cache
      return [2694490, 9005, 9006].includes(id) || (id >= 20_000 && id < 30_000) ? null : drawing(id, 300, 450);
    },
    clip_picture: async (args) => {
      await wait(120);
      return drawing([...(args.path as string)].reduce((sum, c) => sum + c.charCodeAt(0), 0), 480, 270);
    },
    games: () => ({
      steam: true,
      steamRunning,
      games,
      settings: structuredClone(gameSettings),
      launchOption: "$(last1-panel-cli run) %command%",
      colorProfiles: structuredClone(colorProfiles),
      colorLayer: params.get("vkbasalt") !== "absent",
      // ?testeur=1: tester PC, ?testeur=sans-couche: layer missing, ?testeur=60hz: slow screen
      frameGen: params.get("testeur")
        ? {
            installed: params.get("testeur") !== "sans-couche",
            lsfg: params.get("testeur") === "lsfg",
            slowScreen: params.get("testeur") === "60hz" ? 60 : null,
            lastGames: [
              { game: "1091500", when: Math.floor(Date.now() / 1000) - 7200, loaded: true, presents: 182400, generated: 90120, heldBack: null, alert: null },
              { game: "1245620", when: Math.floor(Date.now() / 1000) - 86400, loaded: true, presents: null, generated: null, heldBack: "swapchain 0x5: pass-through (surface capabilities unavailable)", alert: null },
            ],
          }
        : null,
      // ?smooth=non: card or driver without Smooth Motion
      smoothMotion: params.get("smooth") !== "non",
    }),
    color_profiles: () => ({ profiles: structuredClone(colorProfiles), tray }),
    save_color_profile: async (args) => {
      await wait(150);
      const next = Math.max(0, ...colorProfiles.map((p) => Number(p.id.slice(1)) || 0)) + 1;
      const id = (args.id as string | null) ?? `p${next}`;
      const profile: ColorProfile = { id, name: (args.name as string).trim() || "Sans nom", color: args.color as ColorAdjust, vibrance: args.vibrance as number };
      colorProfiles = colorProfiles.some((p) => p.id === id) ? colorProfiles.map((p) => (p.id === id ? profile : p)) : [...colorProfiles, profile];
      return structuredClone(profile);
    },
    apply_color_profile: async (args) => {
      await wait(plasma ? 100 : 700);
      const profile = colorProfiles.find((p) => p.id === args.id);
      const name = args.output as string;
      colors[name].adjust = structuredClone(profile?.color ?? { red: { ...neutral }, green: { ...neutral }, blue: { ...neutral } });
      if (!amd) colors[name].vibrance = profile?.vibrance ?? 50;
    },
    set_tray: (args) => {
      tray = args.shown as boolean;
    },
    delete_color_profile: async (args) => {
      await wait(150);
      colorProfiles = colorProfiles.filter((p) => p.id !== args.id);
    },
    save_game_settings: async (args) => {
      await wait(200);
      gameSettings = args.settings as GamesSettings;
    },
    performance_report: async () => {
      await wait(400);
      const open = (fix: string) => !perfFixed.has(fix);
      const checks = [
        // ?reprise=refusee: the core's own words (display/hypr_health.rs)
        ...(params.get("reprise") === "refusee" && open("hyprland-lua")
          ? [{
              id: "hyprland-config",
              level: "problem",
              title: say("Hyprland n'utilise plus votre configuration", "Hyprland no longer uses your configuration"),
              detail: say(
                "Depuis sa version 0.57, Hyprland ne lit plus hyprland.conf : il démarre sur une configuration d'exemple (clavier, raccourcis, barre et applications de démarrage perdus). La vôtre est intacte, Last1 Panel la reprend au nouveau format. Il a déjà essayé, Hyprland a refusé le résultat : hyprland.lua:42: unknown field 'special_scale_factor'",
                "Since version 0.57, Hyprland no longer reads hyprland.conf: it starts on an example configuration (keyboard, shortcuts, bar and startup apps lost). Yours is intact, Last1 Panel carries it over to the new format. It already tried, Hyprland refused the result: hyprland.lua:42: unknown field 'special_scale_factor'",
              ),
              fix: "hyprland-lua",
            }]
          : []),
        ...(open("gpu-power-max")
          ? [{ id: "gpu-limited", level: "warning", title: say("Votre carte graphique peut aller plus vite", "Your graphics card can go faster"), detail: say("Elle est bridée à 170 W alors qu'elle peut aller à 180 W. Un clic la libère, pour de bon.", "It's held at 170 W but can go up to 180 W. One click frees it, for good."), fix: "gpu-power-max" }]
          : [{ id: "gpu-limited", level: "ok", title: "Votre carte graphique donne tout dans les jeux", detail: "Rien ne la retient. Pour encore plus d'images : DLSS en Qualité dans le jeu.", fix: null }]),
        ...(open("x3d-cache")
          ? [{ id: "x3d", level: "problem", title: "Les jeux tournent sans la 3D V-Cache", detail: say("Processeur X3D en mode « frequency » : les jeux partent sur le bloc sans 3D V-Cache, beaucoup d'images en moins quand le processeur limite.", "X3D processor in “frequency” mode: games go to the block without 3D V-Cache, far fewer frames when the processor is the limit."), fix: "x3d-cache" }]
          : [{ id: "x3d", level: "ok", title: "Jeux sur la 3D V-Cache", detail: "Mode « cache ».", fix: null }]),
        ...(lowLatencyForced
          ? [{ id: "low-latency", level: "warning", title: "Mode de faible latence forcé (Last1 Panel)", detail: say("Une seule image préparée d'avance : quand le processeur et la carte prennent chacun autant de temps (jeux Unreal Engine 5), ils s'attendent l'un l'autre et les images par seconde chutent.", "Only one frame prepared ahead: when the processor and the card each take as long (Unreal Engine 5 games), they wait for each other and the frame rate drops."), fix: "low-latency" }]
          : []),
        ...(open("ntsync")
          ? [{ id: "ntsync", level: "warning", title: "NTSync absent", detail: say("Proton synchronise alors les fils des jeux sans l'aide du noyau : plus de travail pour le processeur.", "Proton then syncs game threads without the kernel's help: more work for the processor."), fix: "ntsync" }]
          : [{ id: "ntsync", level: "ok", title: "NTSync", detail: "Disponible pour Proton.", fix: null }]),
        ...(open("shader-cache")
          ? [{ id: "shader-cache", level: "warning", title: "Cache des shaders limité à 1 Go", detail: say("Les shaders d'un gros jeu (Unreal Engine 5) n'y tiennent pas et se recompilent à chaque partie : saccades, chutes d'images par seconde.", "The shaders of a big game (Unreal Engine 5) don't fit and get compiled again every time: stutter, frame rate drops."), fix: "shader-cache" }]
          : [{ id: "shader-cache", level: "info", title: "Cache des shaders agrandi à la prochaine connexion", detail: "C'est fait : Steam et ses jeux le prendront après un redémarrage du PC (ou une déconnexion-reconnexion).", fix: "restart" }]),
        ...(open("zram")
          ? [{ id: "swap", level: "info", title: "Conseil : mémoire bien remplie pendant les parties", detail: say("3 Go de programmes en arrière-plan sont sur le disque pour laisser la mémoire au jeu. La mémoire compressée (zram, comme CachyOS) les garderait en mémoire, bien plus vite à reprendre.", "3 GB of background programs are on the disk to leave the memory to the game. Compressed memory (zram, like CachyOS) would keep them in memory, much faster to pick up."), fix: "zram" }]
          : []),
        { id: "rebar", level: "warning", title: "Resizable BAR désactivé", detail: say("Le processeur ne voit la mémoire de la carte que par une fenêtre de 256 Mo, ce qui freine les jeux DirectX 12 (VKD3D-Proton). À activer dans le BIOS : Resizable BAR et Above 4G Decoding.", "The processor only sees the card's memory through a 256 MB window, which slows DirectX 12 games down (VKD3D-Proton). Turn on in the BIOS: Resizable BAR and Above 4G Decoding."), fix: null },
        ...(open("scheduler")
          ? [{ id: "scheduler", level: "info", title: "Ordonnanceur lavd actif", detail: say("Conçu pour le Steam Deck : aucun gain d'images par seconde prouvé, et des chutes rapportées. go-to-linux garde celui du noyau.", "Made for the Steam Deck: no proven frame rate gain, and drops reported. go-to-linux keeps the kernel's."), fix: "scheduler" }]
          : []),
        { id: "power", level: "ok", title: "Mode performance", detail: "Processeur à pleine vitesse.", fix: null },
        { id: "vulkan", level: "ok", title: "Pilotes Vulkan installés", detail: "En 64 et 32 bits, pour les jeux Proton (nvidia-utils, lib32-nvidia-utils).", fix: null },
        { id: "driver-update", level: "ok", title: "Pilote graphique à jour", detail: "nvidia 595.58.03 : la version la plus récente des dépôts.", fix: null },
      ];
      const facts: [string, string][] = [
        ["Processeur", "AMD Ryzen 9 7950X3D 16-Core Processor"],
        ["Fréquence du processeur", "amd-pstate-epp / powersave / performance"],
        ["Profil d'énergie", "performance"],
        ["Ordonnanceur", open("scheduler") ? "lavd" : "celui du noyau"],
        ["Noyau", "6.17.2-2-cachyos"],
        ["Carte card1", "GeForce RTX 4070 (nvidia 595.58.03)"],
        ["Proton par défaut (Steam)", "proton-cachyos-slr"],
        ["Derniers jeux lancés", "ARC Raiders (proton-cachyos-slr), Cyberpunk 2077 (proton-cachyos-slr)"],
        ["Mémoire", "32 Go"],
      ];
      const sessions = [
        { program: "PioneerGame.exe", started: "2026-10-18 21:04", minutes: 32, fpsAverage: 58, fpsOnePercentLow: 31, cpuLoad: 45, gpuLoad: 60, gpuClock: 2610, limit: "cpu", details: ["dessinée par GeForce RTX 3080 Laptop GPU", "carte 95 W (au plus 130 W)", "processeur jusqu'à 96 °C, 3200 MHz en moyenne", "processeur 45 W", "processeur en balance_performance", "processeur limité à 45 W, 90 W en pointe", "processeur bridé par la chaleur 14 fois", "image affichée par une autre puce (portable hybride)"], timeline: Array.from({ length: 30 }, (_, i) => ({ minute: Math.round((i + 0.5) * 10.7) / 10, fps: Math.round(110 - i * 1.6 + Math.sin(i) * 6), fpsLow: Math.round(80 - i * 1.4 + Math.cos(i) * 8), cpuLoad: 45, gpuLoad: 60 })) },
        { program: "Cyberpunk2077.exe", started: "2026-10-17 20:12", minutes: 75, fpsAverage: 96, fpsOnePercentLow: 71, cpuLoad: 38, gpuLoad: 98, gpuClock: 2745, limit: "gpu", details: [], timeline: [] },
      ];
      const text = ["Last1 Panel — diagnostic des performances", "", ...facts.map(([n, v]) => `${n} : ${v}`), "", ...checks.map((c) => `[${c.level}] ${c.title} — ${c.detail}`)].join("\n");
      // the Steam game behind each program. ?parties=inconnues: a core that doesn't know
      if (params.get("parties") !== "inconnues") {
        Object.assign(sessions[0], { game: { appId: 1808500, name: "ARC Raiders" } });
        Object.assign(sessions[1], { game: { appId: 1091500, name: "Cyberpunk 2077" } });
      }
      return { checks, facts, sessions, text, goToLinux: !params.get("arch") };
    },
    performance_fix: async (args) => {
      await wait(600);
      const fixes = args.fixes as string[];
      if (fixes.includes("restart")) {
        window.location.reload();
        return { notices: [], failed: [] };
      }
      // ?fail=ntsync,zram: these ones don't work
      const refused = (params.get("fail") ?? "").split(",");
      const done = fixes.filter((fix) => !refused.includes(fix));
      for (const fix of done) perfFixed.add(fix);
      if (done.includes("low-latency")) lowLatencyForced = false;
      return {
        notices: done.includes("shader-cache") ? ["Cache des shaders agrandi : il vaudra après une déconnexion-reconnexion (ou un redémarrage)."] : [],
        failed: fixes.filter((fix) => refused.includes(fix)).map((fix) => ({ fix, reason: "Une autre installation de paquets n'a pas fini. Réessayez dans quelques minutes." })),
      };
    },
    link_game_color: async (args) => {
      await wait(200);
      const id = String(args.appId);
      const next = profile({ ...gameSettings.perGame[id], colorProfile: (args.profile as string | null) ?? null });
      gameSettings.perGame[id] = next;
      if (JSON.stringify(next) === JSON.stringify(profile({}))) delete gameSettings.perGame[id];
      const game = games.find((g) => g.appId === args.appId);
      if (!args.profile || !game || game.wrapped) return { needsSteamClosed: false };
      if (steamRunning) return { needsSteamClosed: true };
      game.wrapped = true;
      game.launchOptions = `$(last1-panel-cli run) ${game.launchOptions || "%command%"}`;
      return { needsSteamClosed: false };
    },
    close_steam_and_wrap: async (args) => {
      await wait(1500);
      const ids = args.appIds as number[];
      for (const game of games.filter((g) => ids.includes(g.appId) && !g.wrapped)) {
        game.wrapped = true;
        game.launchOptions = `$(last1-panel-cli run) ${game.launchOptions || "%command%"}`;
      }
      return ids.length;
    },
    set_wrapped: async (args) => {
      await wait(steamRunning ? 1500 : 300);
      const ids = args.appIds as number[];
      let count = 0;
      for (const game of games) {
        if (!ids.includes(game.appId) || game.wrapped === args.wrapped) continue;
        game.wrapped = args.wrapped as boolean;
        game.launchOptions = game.wrapped ? `$(last1-panel-cli run) ${game.launchOptions || "%command%"}` : game.launchOptions.replace("$(last1-panel-cli run) ", "");
        count++;
      }
      return count;
    },
  };

  mockWindows("main");
  mockIPC(async (cmd, args) => {
    const handler = commands[cmd];
    if (!handler) throw `commande simulée inconnue : ${cmd}`;
    return handler((args ?? {}) as Record<string, unknown>);
  });
}
