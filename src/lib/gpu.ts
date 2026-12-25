// Graphics card settings, before they're sent to the card.

import type { Fans, Tuning } from "$lib/api/types";

export type FanMode = Fans["mode"];
export type FanPoint = [temperature: number, speed: number];

/** What the page edits: the fans keep the speed and the curve of the modes not in use. */
export interface GpuDraft {
  powerCap: number | null;
  gpuOffset: number | null;
  memOffset: number | null;
  mode: FanMode;
  percent: number;
  points: FanPoint[];
}

const CURVE: FanPoint[] = [
  [30, 25],
  [50, 35],
  [65, 55],
  [75, 75],
  [85, 100],
];

export const draftOf = ({ powerCap, gpuOffset, memOffset, fans }: Tuning): GpuDraft => ({
  powerCap,
  gpuOffset,
  memOffset,
  mode: fans.mode,
  percent: fans.mode === "fixed" ? fans.percent : 50,
  points: (fans.mode === "curve" && fans.points.length >= 2 ? fans.points : CURVE).map(([a, b]) => [a, b]),
});

/** Settings exactly as they'll be sent to the card. */
export function tuningOf(draft: GpuDraft): Tuning {
  const fans: Fans =
    draft.mode === "auto"
      ? { mode: "auto" }
      : draft.mode === "fixed"
        ? { mode: "fixed", percent: draft.percent }
        : { mode: "curve", points: draft.points.map(([a, b]) => [Number(a), Number(b)]) };
  return { powerCap: draft.powerCap, fans, gpuOffset: draft.gpuOffset, memOffset: draft.memOffset };
}

/** Something to apply (Cancel / Apply shows up). */
export const differs = (now: Tuning, draft: GpuDraft): boolean => {
  const key = ({ powerCap, fans, gpuOffset, memOffset }: Tuning) => JSON.stringify([powerCap, fans, gpuOffset, memOffset]);
  return key(tuningOf(draft)) !== key(tuningOf(draftOf(now)));
};

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, Math.round(value)));

/** A point of the curve dragged: it stays between its neighbors. */
export function movePoint(points: FanPoint[], index: number, temperature: number, speed: number): FanPoint[] {
  const left = points[index - 1]?.[0] ?? 19;
  const right = points[index + 1]?.[0] ?? 101;
  return points.map((point, i) => (i === index ? [clamp(temperature, left + 1, right - 1), clamp(speed, 0, 100)] : point));
}
