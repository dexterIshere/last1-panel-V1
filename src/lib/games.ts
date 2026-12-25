// Per-game settings, as the Games page edits them. A game only keeps what differs
// from "All games".

import type { Game, GameProfile, GamesSettings, Output } from "$lib/api/types";
import { plain, same } from "$lib/util/find";

export const EMPTY: GameProfile = {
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

/** Frame rate caps offered. */
export const FPS = [30, 60, 72, 90, 117, 120, 141, 144, 162, 165, 180, 237, 240];

/** Settings with one change, for a game or for all of them ("all"). A game back on
 * the settings of all games is left out. */
export function withChange<K extends keyof GameProfile>(
  settings: GamesSettings,
  target: number | "all",
  key: K,
  value: GameProfile[K],
): GamesSettings {
  if (target === "all") return { ...settings, global: { ...settings.global, [key]: value } };
  const id = String(target);
  const { [id]: before, ...others } = settings.perGame;
  const next = { ...EMPTY, ...before, [key]: value };
  return { ...settings, perGame: same(next, EMPTY) ? others : { ...others, [id]: next } };
}

/** Cap that keeps G-SYNC or FreeSync working: 3 below the screen's refresh rate.
 * Nothing when no screen in use has it turned on. */
export function vrrCap(screens: Output[]): number | null {
  const on = screens.filter((s) => s.enabled && s.currentMode && s.vrr !== null && s.vrr !== "never");
  const screen = on.find((s) => s.primary) ?? on[0];
  if (!screen?.currentMode) return null;
  const cap = Math.round(screen.currentMode.refreshMhz / 1000) - 3;
  return FPS.includes(cap) ? cap : null;
}

/** The installed game a measured program belongs to, only when the names are the
 * same ("Cyberpunk2077.exe", "Cyberpunk 2077"). */
export function gameOf(program: string, games: Game[]): Game | null {
  const bare = (text: string) => plain(text).replace(/[^\p{L}\p{N}]/gu, "");
  const name = bare(program.replace(/\.exe$/i, "").replace(/-win(64|gdk)-shipping$/i, ""));
  if (!name) return null;
  return games.find((g) => [g.name, g.installDir.split("/").pop() ?? ""].some((known) => bare(known) === name)) ?? null;
}
