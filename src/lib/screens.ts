// Screens: how they stand next to each other, what a draft changes, how to go back.

import type { Mode, Output, OutputChange } from "$lib/api/types";

export const sizeKey = (m: Mode): string => `${m.width}x${m.height}`;
const area = (m: Mode) => m.width * m.height;

/** Resolutions of a screen, the sharpest first. */
export const sizes = (output: Output): Mode[] =>
  [...new Map(output.modes.map((m) => [sizeKey(m), m])).values()].sort((a, b) => area(b) - area(a) || b.width - a.width);

/** Refresh rates at the current resolution, the smoothest first. */
export function rates(output: Output): Mode[] {
  const now = output.currentMode;
  if (!now) return [];
  const same = output.modes.filter((m) => sizeKey(m) === sizeKey(now));
  return [...new Map(same.map((m) => [m.refreshMhz, m])).values()].sort((a, b) => b.refreshMhz - a.refreshMhz);
}

/** The same screen at another resolution: same rate if it has it, the closest otherwise. */
export function atSize(output: Output, key: string): Mode | null {
  const rate = output.currentMode?.refreshMhz ?? 0;
  return output.modes
    .filter((m) => sizeKey(m) === key)
    .reduce<Mode | null>((best, m) => (best && Math.abs(best.refreshMhz - rate) <= Math.abs(m.refreshMhz - rate) ? best : m), null);
}

const sameMode = (a: Mode | null, b: Mode | null) => a?.width === b?.width && a?.height === b?.height && a?.refreshMhz === b?.refreshMhz;

/** What the draft changes on this screen, null when nothing does (no Cancel / Apply). */
export function changes(now: Output, draft: Output): OutputChange | null {
  const c: OutputChange = { name: draft.name };
  if (draft.enabled !== now.enabled) c.enabled = draft.enabled;
  if (draft.currentMode && !sameMode(draft.currentMode, now.currentMode)) c.mode = draft.currentMode;
  if (draft.scale !== now.scale) c.scale = draft.scale;
  if (draft.rotation !== now.rotation) c.rotation = draft.rotation;
  if (draft.vrr !== now.vrr && draft.vrr) c.vrr = draft.vrr;
  if (draft.hdr !== now.hdr && draft.hdr !== null) c.hdr = draft.hdr;
  if (draft.bitDepth !== now.bitDepth && draft.bitDepth !== null) c.bitDepth = draft.bitDepth;
  if (draft.primary && !now.primary) c.primary = true;
  return Object.keys(c).length > 1 ? c : null;
}

/** Full state of a screen, to go back to. */
export const restore = (o: Output): OutputChange => ({
  name: o.name,
  enabled: o.enabled,
  ...(o.currentMode ? { mode: o.currentMode } : {}),
  position: o.position,
  scale: o.scale,
  rotation: o.rotation,
  ...(o.vrr ? { vrr: o.vrr } : {}),
  ...(o.hdr !== null ? { hdr: o.hdr } : {}),
  ...(o.bitDepth !== null ? { bitDepth: o.bitDepth } : {}),
  ...(o.primary ? { primary: true } : {}),
});

export interface Place {
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Where each screen stands, in the desktop's pixels from the top-left corner. Screens
 * that are off have no place: they go on the right. */
export function places(outputs: Output[]): { width: number; height: number; screens: Place[] } {
  const box = (o: Output) => {
    const mode = o.currentMode ?? o.preferredMode ?? o.modes[0] ?? { width: 1920, height: 1080 };
    const scale = o.scale > 0 ? o.scale : 1;
    const [width, height] = [mode.width / scale, mode.height / scale];
    return o.rotation === "left" || o.rotation === "right" ? { width: height, height: width } : { width, height };
  };
  const screens: Place[] = outputs.filter((o) => o.enabled).map((o) => ({ name: o.name, ...o.position, ...box(o) }));
  const left = Math.min(...screens.map((s) => s.x));
  const top = Math.min(...screens.map((s) => s.y));
  for (const s of screens) {
    s.x -= left;
    s.y -= top;
  }
  for (const o of outputs.filter((o) => !o.enabled)) {
    screens.push({ name: o.name, x: Math.max(0, ...screens.map((s) => s.x + s.width)), y: 0, ...box(o) });
  }
  return {
    width: Math.max(1, ...screens.map((s) => s.x + s.width)),
    height: Math.max(1, ...screens.map((s) => s.y + s.height)),
    screens,
  };
}
