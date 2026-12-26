// types shared with the Rust core (core/src, serialized as camelCase)

import type { Lang } from "$lib/i18n.svelte";

export type Vendor = "nvidia" | "amd" | "intel" | "other";
export type Desktop = "hyprland" | "plasma" | "other";

export interface Gpu {
  card: string;
  pciSlot: string;
  vendor: Vendor;
  name: string | null;
  driver: string | null;
  driverVersion: string | null;
  bootVga: boolean;
  /** iGPU, built into the CPU. */
  integrated: boolean;
  /** The games GPU (core/src/system/gpu.rs, choose_games). */
  games: boolean;
}

export interface Features {
  /** The player can pick the main screen. */
  primary: boolean;
  bitDepths: number[];
  liveColor: boolean;
  readOnly: string | null;
}

/** Installed tools the settings depend on. */
export interface Tools {
  nvibrant: boolean;
  lact: boolean;
  lactRunning: boolean;
  /** LACT can be installed by the button (Arch, CachyOS). */
  pacman: boolean;
  mangohud: boolean;
  dlssSwapper: boolean;
  steam: boolean;
}

export interface SystemInfo {
  version: string;
  lang: Lang;
  desktop: Desktop;
  features: Features | null;
  gpus: Gpu[];
  tools: Tools;
}

// colors

export interface Channel {
  brightness: number;
  contrast: number;
  gamma: number;
}

/** Red, green and blue curves applied to the screen. */
export interface ColorAdjust {
  red: Channel;
  green: Channel;
  blue: Channel;
  /** "All" sliders (UI only). */
  all?: Channel;
  /** Per-channel sliders. Left at default, "All" applies. */
  own?: OwnChannels;
}

export interface OwnChannels {
  red: Channel;
  green: Channel;
  blue: Channel;
}

export interface ColorState {
  output: string;
  adjust: ColorAdjust;
  vibrance: number;
  vibranceUnavailable: string | null;
  colorUnavailable: string | null;
  replacedProfile: string | null;
}

// display

export interface Mode {
  width: number;
  height: number;
  refreshMhz: number;
}

export type Rotation = "normal" | "left" | "inverted" | "right";
export type Vrr = "never" | "always" | "fullscreen";

export interface Position {
  x: number;
  y: number;
}

export interface Output {
  name: string;
  label: string;
  enabled: boolean;
  /** Exactly one of the lit screens, when there are several. */
  primary: boolean;
  /** `primary` only because nobody picked one: games open where the player is. */
  primaryByDefault: boolean;
  /** The screen it shows the same picture as: it has no place of its own. */
  mirrorOf: string | null;
  modes: Mode[];
  currentMode: Mode | null;
  preferredMode: Mode | null;
  /** On the desktop, in its own pixels (scaled and turned). */
  position: Position;
  scale: number;
  rotation: Rotation;
  vrr: Vrr | null;
  hdr: boolean | null;
  bitDepth: number | null;
  iccProfile: string | null;
}

export interface OutputChange {
  name: string;
  enabled?: boolean;
  primary?: boolean;
  mode?: Mode;
  position?: Position;
  scale?: number;
  rotation?: Rotation;
  vrr?: Vrr;
  hdr?: boolean;
  bitDepth?: number;
}

/** A screen change shown, not kept yet. */
export interface OutputsTrial {
  /** Screens as they are now. */
  outputs: Output[];
  /** Seconds left to answer, else the screens go back by themselves. 0: nothing to answer,
   * either nothing changed or it's kept already (only places, or the main screen). */
  seconds: number;
}

// GPU (LACT)

export interface GpuDevice {
  id: string;
  name: string;
  integrated: boolean;
  pciSlot: string;
}

export interface GpuStats {
  temperatures: Record<string, number>;
  fanPercent: number | null;
  fanRpm: number | null;
  fanAuto: boolean;
  power: number | null;
  powerCap: number | null;
  powerCapMin: number | null;
  powerCapMax: number | null;
  powerCapDefault: number | null;
  gpuClock: number | null;
  vramClock: number | null;
  vramUsed: number | null;
  vramTotal: number | null;
  busyPercent: number | null;
}

export interface OffsetRange {
  current: number;
  min: number;
  max: number;
}

export type Fans = { mode: "auto" } | { mode: "fixed"; percent: number } | { mode: "curve"; points: [number, number][] };

export interface Tuning {
  powerCap: number | null;
  fans: Fans;
  gpuOffset: number | null;
  memOffset: number | null;
}

/** What a card's fans take. The core sticks to it whatever the page sends. */
export interface FanLimits {
  /** Why they can't be set: only "auto" is left then. */
  unavailable: string | null;
  /** Lowest speed, fixed or in a curve. */
  minPercent: number;
  /** Temperatures a curve can use. */
  minTemperature: number;
  maxTemperature: number;
  /** How many points a curve has. */
  minPoints: number;
  maxPoints: number;
  /** A curve this card accepts, to start from. */
  curve: [number, number][];
}

export interface GpuTuning {
  tuning: Tuning;
  /** The laptop sets this card's power itself, no limit to choose. */
  powerByLaptop: boolean;
  gpuOffset: OffsetRange | null;
  memOffset: OffsetRange | null;
  fans: FanLimits;
  stats: GpuStats;
}

// games

export type Toggle = "app" | "on" | "off";
export type LowLatency = "app" | "on" | "ultra";

export interface GameProfile {
  fpsLimit: number | null;
  vsync: Toggle;
  lowLatency: LowLatency;
  anisotropic: number | null;
  dlssLatest: boolean | null;
  dlssIndicator: boolean | null;
  smoothMotion: boolean | null;
  /** Last1 Panel frame gen (testers). Missing means on. */
  frameGeneration: boolean | null;
  hdr: boolean | null;
  overlay: boolean | null;
  /** Color profile (id), only inside the game's window. */
  colorProfile: string | null;
}

/** Color profile saved under a name. */
export interface ColorProfile {
  id: string;
  name: string;
  color: ColorAdjust;
  vibrance: number;
}

/** In-game performance check (core/src/system/diagnostic.rs). */
export type PerfLevel = "problem" | "warning" | "info" | "ok";
export type PerfFix =
  | "low-latency"
  | "install-mango-hud"
  | "wrap-games"
  | "performance"
  | "ntsync"
  | "shader-cache"
  | "split-lock"
  | "x3d-cache"
  | "scheduler"
  | "zram"
  | "restart"
  | "vulkan-driver"
  | "system-update"
  | "hyprland-lua"
  | "game-mode"
  | "panel-self-refresh"
  | "cpu-power-limit"
  | "gpu-power-max"
  | "razer-cooling"
  | "game-textures";

/** What a click on a fix did, or on "Fix everything" (performance_fix). */
export interface PerfFixed {
  /** What changed that can't be seen yet, or is left for the player to do (log back in...). */
  notices: string[];
  /** Fixes that didn't work, and why. The others did. */
  failed: PerfNotFixed[];
}

export interface PerfNotFixed {
  fix: PerfFix;
  reason: string;
}

export interface PerfCheck {
  id: string;
  level: PerfLevel;
  title: string;
  detail: string;
  /** Fix Last1 Panel does by itself (its own settings). */
  fix: PerfFix | null;
}

/** Game session measured by MangoHud (core/src/system/sessions.rs). */
export interface GameSession {
  program: string;
  /** The Steam game this program belongs to. Missing: not Steam's, uninstalled, or not known. */
  game?: { appId: number; name: string } | null;
  started: string;
  minutes: number;
  /** Frame gen sits above the measurement, so the average is unknown (0). */
  generatedFrames?: boolean;
  fpsAverage: number;
  /** 1% low FPS. */
  fpsOnePercentLow: number;
  cpuLoad: number;
  gpuLoad: number;
  gpuClock: number;
  limit: "gpu" | "cpu" | "cap" | "loading" | "?";
  /** Context around the session: GPU, power, temps, CPU mode, throttling... */
  details: string[];
  /** The session over time (60 points max). */
  timeline: Point[];
}

/** One point in a session (average of a slice of the MangoHud log). */
export interface Point {
  minute: number;
  fps: number;
  fpsLow: number;
  cpuLoad: number;
  gpuLoad: number;
}

export interface PerfReport {
  checks: PerfCheck[];
  facts: [string, string][];
  sessions: GameSession[];
  /** Report text to copy. */
  text: string;
  /** PC set up by go-to-linux (it applies the tweaks). Otherwise each check says how to fix it. */
  goToLinux: boolean;
}

/** Shaders Steam is compiling right now (games/shaders.rs). */
export interface Precache {
  /** Game name in Steam (otherwise "AppId N"). */
  game: string | null;
  /** Progress as Steam counts it. Missing means not started yet. */
  done: number | null;
  total: number | null;
  /** Progress is readable (false for Flatpak Steam or an unknown version). */
  readable: boolean;
  /** fossilize_replay processes. */
  processes: number;
  /** CPU time used, in hundredths of a second. */
  cpuTicks: number;
  /** How many seconds the compile has been running. */
  runningSecs: number | null;
  /** Cores Steam gives it (if Steam says), and the CPU's cores. */
  threads: number | null;
  cores: number;
  /** Steam started before it got every core, a restart compiles faster. */
  restartToSpeedUp: boolean;
}

/** Link between a game and a color profile. */
export interface GameLink {
  /** Last1 Panel's launch option is missing and Steam is open. */
  needsSteamClosed: boolean;
}

export interface ColorProfiles {
  profiles: ColorProfile[];
  /** Tray icon shown. */
  tray: boolean;
}

export interface GamesSettings {
  global: GameProfile;
  perGame: Record<string, GameProfile>;
}

export interface Game {
  appId: number;
  name: string;
  installDir: string;
  launchOptions: string;
  wrapped: boolean;
}

export interface GamesInfo {
  steam: boolean;
  steamRunning: boolean;
  games: Game[];
  settings: GamesSettings;
  /** Launch option to put in Steam. */
  launchOption: string;
  colorProfiles: ColorProfile[];
  /** Vulkan layer for game colors is installed. */
  colorLayer: boolean;
  /** Last1 Panel frame gen, tester PCs only. */
  frameGen: FrameGenInfo | null;
  /** Smooth Motion works on this PC (RTX 40 or newer, driver, driver layer). */
  smoothMotion: boolean;
}

/** Frame gen being tested on tester PCs. */
export interface FrameGenInfo {
  /** Vulkan layer installed (package or AppImage). */
  installed: boolean;
  /** lsfg-vk (Lossless Scaling) installed, so ours doesn't apply. */
  lsfg: boolean;
  /** Images a second the screen shows, when that's too few for it. */
  slowScreen: number | null;
  /** Last session of each game. */
  lastGames: FrameGenGame[];
}

/** What the layer did during a session. */
export interface FrameGenGame {
  /** Steam app id (or the program name). */
  game: string;
  /** Session start (unix seconds). */
  when: number;
  /** The layer got loaded. */
  loaded: boolean;
  /** Session over: total frames shown, and how many were generated. */
  presents: number | null;
  generated: number | null;
  /** Why it stayed out of the way (the layer's own text, in English). */
  heldBack: string | null;
  alert: string | null;
}

/** Pointer set by the desktop (libinput): acceleration, sensitivity. */
export interface PointerState {
  /** Plugged-in mice (touchpads left out). */
  mice: string[];
  acceleration: boolean;
  /** libinput speed, -1 to 1 (0 is the mouse's own). */
  speed: number;
  /** Why the desktop can't be set from here. */
  unavailable: string | null;
}

export interface DpiStage {
  id: string;
  dpi: number;
  active: boolean;
}

/** Gaming mouse configured in its onboard memory (libratbag). */
export interface GamingMouse {
  id: string;
  name: string;
  profile: string;
  stages: DpiStage[];
  dpiChoices: number[];
  /** Polling rate (Hz). */
  rate: number | null;
  rateChoices: number[];
}

export interface Ratbag {
  /** libratbag installed. */
  installed: boolean;
  mice: GamingMouse[];
}

export interface MouseState {
  pointer: PointerState;
  ratbag: Ratbag;
}

/** One clip video (core/src/clips.rs). */
export interface Clip {
  name: string;
  path: string;
  /** Bytes. */
  size: number;
  /** Unix seconds. */
  modified: number;
}

export interface ClipsState {
  /** gpu-screen-recorder installed. */
  installed: boolean;
  /** The desktop gives Last1 Panel F8 and F9 (Hyprland, KDE Plasma). */
  hotkeys: boolean;
  enabled: boolean;
  /** Vice (installed by the player) handles clips, so Last1 Panel steps aside. */
  vice: boolean;
  folder: string;
  clips: Clip[];
}

/** Release notes for the installed version (core/src/release_notes.rs). */
export interface News {
  version: string;
  notes: string[];
}
