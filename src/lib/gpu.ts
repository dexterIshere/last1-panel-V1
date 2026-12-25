// Graphics card settings, before they're sent to the card.

import type { FanLimits, Fans, Tuning } from "$lib/api/types";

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

/** `limits`: what this card's fans take. */
export const draftOf = ({ powerCap, gpuOffset, memOffset, fans }: Tuning, limits: FanLimits): GpuDraft => ({
  powerCap,
  gpuOffset,
  memOffset,
  // fans that can't be set: anything else than automatic would be refused, the power with it
  mode: limits.unavailable ? "auto" : fans.mode,
  percent: fans.mode === "fixed" ? fans.percent : Math.max(50, limits.minPercent),
  points: (fans.mode === "curve" && fans.points.length >= 2 ? fans.points : limits.curve).map(([a, b]) => [a, b]),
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
export const differs = (now: Tuning, draft: GpuDraft, limits: FanLimits): boolean => {
  const key = ({ powerCap, fans, gpuOffset, memOffset }: Tuning) => JSON.stringify([powerCap, fans, gpuOffset, memOffset]);
  return key(tuningOf(draft)) !== key(tuningOf(draftOf(now, limits)));
};

const clamp = (value: number, min: number, max: number) => Math.min(max, Math.max(min, Math.round(value)));

/** Lowest temperature of the drawing: nothing happens under 20 °C. */
export const coldest = (limits: FanLimits) => Math.max(20, limits.minTemperature);

/** A point of the curve dragged: it stays between its neighbors, and within what the card
 * takes. Speed never goes down as it heats up, the core would straighten it. */
export function movePoint(points: FanPoint[], index: number, temperature: number, speed: number, limits: FanLimits): FanPoint[] {
  const [left, right] = [points[index - 1], points[index + 1]];
  const moved: FanPoint = [
    clamp(temperature, left ? left[0] + 1 : coldest(limits), right ? right[0] - 1 : limits.maxTemperature),
    clamp(speed, left?.[1] ?? limits.minPercent, right?.[1] ?? 100),
  ];
  return points.map((point, i) => (i === index ? moved : point));
}

/** Typed values: back in order and within what the card takes, whatever was typed. */
export function tidyCurve(points: FanPoint[], limits: FanLimits): FanPoint[] {
  let speed = limits.minPercent;
  return points
    .map(([a, b]): FanPoint => [clamp(Number(a) || 0, coldest(limits), limits.maxTemperature), clamp(Number(b) || 0, limits.minPercent, 100)])
    .sort((a, b) => a[0] - b[0])
    .map(([a, b]) => [a, (speed = Math.max(speed, b))]);
}
