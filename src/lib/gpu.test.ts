import { expect, test } from "bun:test";
import type { FanLimits, Tuning } from "$lib/api/types";
import { differs, draftOf, movePoint, tidyCurve, tuningOf, type FanPoint } from "./gpu";

const card: Tuning = { powerCap: null, fans: { mode: "auto" }, gpuOffset: null, memOffset: null };
const geforce: FanLimits = {
  unavailable: null,
  minPercent: 30,
  minTemperature: 0,
  maxTemperature: 100,
  minPoints: 2,
  maxPoints: 10,
  curve: [
    [30, 30],
    [85, 100],
  ],
};

test("Cancel / Apply shows up only when the card has something to receive", () => {
  const draft = draftOf(card, geforce);
  expect(differs(card, draft, geforce)).toBe(false);
  draft.powerCap = 180;
  expect(differs(card, draft, geforce)).toBe(true);
  draft.powerCap = null;
  // the speed of a mode not in use changes nothing on the card
  draft.percent = 70;
  expect(differs(card, draft, geforce)).toBe(false);
  draft.mode = "fixed";
  expect(differs(card, draft, geforce)).toBe(true);
  expect(tuningOf(draft)).toEqual({ powerCap: null, fans: { mode: "fixed", percent: 70 }, gpuOffset: null, memOffset: null });
});

test("a point of the fan curve stays between its neighbors, and within what the card takes", () => {
  const points: FanPoint[] = [
    [30, 30],
    [50, 35],
    [85, 100],
  ];
  expect(movePoint(points, 1, 60.4, 41.6, geforce)[1]).toEqual([60, 42]);
  expect(movePoint(points, 1, 5, -20, geforce)[1]).toEqual([31, 30]);
  expect(movePoint(points, 0, 5, 90, geforce)[0]).toEqual([20, 35]);
  expect(movePoint(points, 2, 400, 400, geforce)[2]).toEqual([100, 100]);
  expect(movePoint(points, 0, 5, 0, { ...geforce, minTemperature: 25, minPercent: 35 })[0]).toEqual([25, 35]);
  expect(points[1]).toEqual([50, 35]);
});

test("typed values: in order, never below the card's minimum, never slower as it heats up", () => {
  const typed: FanPoint[] = [
    [80, 60],
    [40, 0],
    [120, 45],
  ];
  expect(tidyCurve(typed, geforce)).toEqual([
    [40, 30],
    [80, 60],
    [100, 60],
  ]);
});

test("a new curve starts from the one the card gives", () => {
  expect(draftOf(card, geforce).points).toEqual(geforce.curve);
  expect(draftOf(card, { ...geforce, minPercent: 60 }).percent).toBe(60);
});

test("fans that can't be set are left automatic, the power still goes through", () => {
  const locked = { ...geforce, unavailable: "Cette carte règle ses ventilateurs elle-même." };
  const curve: Tuning = { ...card, fans: { mode: "curve", points: geforce.curve } };
  const draft = draftOf(curve, locked);
  expect(differs(curve, draft, locked)).toBe(false);
  draft.powerCap = 180;
  expect(tuningOf(draft)).toEqual({ ...card, powerCap: 180 });
});
