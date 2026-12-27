// Typed Rust commands (src-tauri/src/commands.rs). Errors come back as text
// in the UI language, show them as is.

import { invoke } from "@tauri-apps/api/core";
import { t, type Lang } from "$lib/i18n.svelte";
import type {
  ClipsState,
  ColorAdjust,
  ColorProfile,
  ColorProfiles,
  GameLink,
  PerfFix,
  PerfFixed,
  Precache,
  PerfReport,
  ColorState,
  GamesInfo,
  GamesSettings,
  GpuDevice,
  GpuStats,
  GpuTuning,
  MouseState,
  News,
  Output,
  OutputChange,
  OutputsTrial,
  SystemInfo,
  Tuning,
} from "./types";

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return t("erreur inconnue", "unknown error");
}

export const api = {
  systemInfo: () => invoke<SystemInfo>("system_info"),
  setLanguage: (lang: Lang) => invoke<void>("set_language", { lang }),

  outputs: () => invoke<Output[]>("outputs"),
  /** Shows the changes, to answer with `confirmOutputs`: without an answer the core puts
   * the screens back, window open or not. */
  tryOutputs: (changes: OutputChange[]) => invoke<OutputsTrial>("try_outputs", { changes }),
  /** Keeps the change, or goes back. An error when it's too late to keep it. */
  confirmOutputs: (keep: boolean) => invoke<Output[]>("confirm_outputs", { keep }),

  colorState: (output: string) => invoke<ColorState>("color_state", { output }),
  setColor: (output: string, adjust: ColorAdjust) => invoke<void>("set_color", { output, adjust }),
  setVibrance: (output: string, percent: number) => invoke<void>("set_vibrance", { output, percent }),

  gpuDevices: () => invoke<GpuDevice[]>("gpu_devices"),
  gpuStats: (id: string) => invoke<GpuStats>("gpu_stats", { id }),
  gpuTuning: (id: string) => invoke<GpuTuning>("gpu_tuning", { id }),
  /** Tries the settings, LACT reverts them if not confirmed in time (returns seconds). */
  gpuTry: (id: string, tuning: Tuning) => invoke<number>("gpu_try", { id, tuning }),
  gpuConfirm: (keep: boolean) => invoke<void>("gpu_confirm", { keep }),
  /** Enables the LACT service (pkexec asks for the password). */
  enableLact: () => invoke<void>("enable_lact"),
  colorProfiles: () => invoke<ColorProfiles>("color_profiles"),
  /** Puts the profile's colors on screen (null `id` means defaults). */
  applyColorProfile: (output: string, id: string | null) => invoke<void>("apply_color_profile", { output, id }),
  setTray: (shown: boolean) => invoke<void>("set_tray", { shown }),
  /** Color profile for a game (null removes it), adds the launch option if missing. */
  linkGameColor: (appId: number, profile: string | null) => invoke<GameLink>("link_game_color", { appId, profile }),
  performanceReport: () => invoke<PerfReport>("performance_report"),
  performanceFix: (fixes: PerfFix[]) => invoke<PerfFixed>("performance_fix", { fixes }),
  /** Closes Steam, sets the launch option for these games, reopens Steam. */
  closeSteamAndWrap: (appIds: number[]) => invoke<number>("close_steam_and_wrap", { appIds }),
  saveColorProfile: (id: string | null, name: string, color: ColorAdjust, vibrance: number) =>
    invoke<ColorProfile>("save_color_profile", { id, name, color, vibrance }),
  deleteColorProfile: (id: string) => invoke<void>("delete_color_profile", { id }),
  updateAvailable: () => invoke<string | null>("update_available"),
  installUpdate: () => invoke<void>("install_update"),
  quit: () => invoke<void>("quit"),
  shaderPrecache: () => invoke<Precache | null>("shader_precache"),
  /** Restarts Steam with every core for compiling. */
  speedUpShaders: () => invoke<void>("speed_up_shaders"),

  games: () => invoke<GamesInfo>("games"),
  saveGameSettings: (settings: GamesSettings) => invoke<void>("save_game_settings", { settings }),
  /** Adds (or removes) the Steam launch option, with Steam closed. */
  setWrapped: (appIds: number[], wrapped: boolean) => invoke<number>("set_wrapped", { appIds, wrapped }),

  /** Cover Steam keeps on this PC for a game (data: URL), null without one. */
  gameCover: (appId: number) => invoke<string | null>("game_cover", { appId }),
  /** Its wide art, or the last played game's (null). */
  gameScene: (appId: number | null) => invoke<string | null>("game_scene", { appId }),

  mouseState: () => invoke<MouseState>("mouse_state"),
  /** Acceleration and sensitivity (libinput speed, -1 to 1), saved and reapplied at login. */
  setPointer: (acceleration: boolean, speed: number) => invoke<void>("set_pointer", { acceleration, speed }),
  /** Writes to the mouse: DPI stages, active stage (index), polling rate. */
  setMouseHardware: (id: string, dpis: number[], active: number, rate: number | null) =>
    invoke<void>("set_mouse_hardware", { id, dpis, active, rate }),
  /** Installs libratbag (pkexec asks for the password). */
  installRatbag: () => invoke<void>("install_ratbag"),

  /** Release notes for the installed version, not dismissed yet. */
  news: () => invoke<News | null>("news"),
  dismissNews: () => invoke<void>("dismiss_news"),

  clipsState: () => invoke<ClipsState>("clips_state"),
  setClips: (enabled: boolean) => invoke<void>("set_clips", { enabled }),
  /** gpu-screen-recorder (pkexec asks for the password). F8/F9 come with it. */
  installClips: () => invoke<void>("install_clips"),
  /** Opens a video or folder with the desktop's default app. */
  openClip: (path: string) => invoke<void>("open_clip", { path }),
  /** A frame of a clip (data: URL), null if it can't be read. */
  clipPicture: (path: string) => invoke<string | null>("clip_picture", { path }),
  openVice: () => invoke<void>("open_vice"),
  deleteClip: (path: string) => invoke<void>("delete_clip", { path }),
};
