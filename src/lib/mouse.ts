// Gaming mouse settings, before they're written to the mouse.

import type { GamingMouse } from "$lib/api/types";

/** What gets written to a gaming mouse. */
export interface MouseDraft {
  dpis: number[];
  active: number;
  rate: number | null;
}

export const draftOf = (mouse: GamingMouse): MouseDraft => ({
  dpis: mouse.stages.map((s) => s.dpi),
  active: Math.max(0, mouse.stages.findIndex((s) => s.active)),
  rate: mouse.rate,
});

/** Something to write (Cancel / Apply shows up). */
export const differs = (mouse: GamingMouse, draft: MouseDraft | undefined): boolean =>
  draft !== undefined && JSON.stringify(draft) !== JSON.stringify(draftOf(mouse));

/** Stops of the DPI slider: the mouse's values, thinned out where one step more can't be
 * felt (a mouse can offer 500 of them), always with its lowest, highest and current one. */
export function dpiStops(choices: number[], now: number): number[] {
  const sorted = [...new Set([...choices, now])].sort((a, b) => a - b);
  const last = sorted[sorted.length - 1];
  const stops: number[] = [];
  for (const dpi of sorted) {
    const before = stops[stops.length - 1];
    if (before === undefined || dpi === now || dpi === last || dpi >= before * 1.015) stops.push(dpi);
  }
  return stops;
}
