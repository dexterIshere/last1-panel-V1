import { expect, test } from "bun:test";
import type { Tuning } from "$lib/api/types";
import { differs, draftOf, movePoint, tuningOf, type FanPoint } from "./gpu";

const card: Tuning = { powerCap: null, fans: { mode: "auto" }, gpuOffset: null, memOffset: null };

test("Cancel / Apply shows up only when the card has something to receive", () => {
  const draft = draftOf(card);
  expect(differs(card, draft)).toBe(false);
  draft.powerCap = 180;
  expect(differs(card, draft)).toBe(true);
  draft.powerCap = null;
  // the speed of a mode not in use changes nothing on the card
  draft.percent = 70;
  expect(differs(card, draft)).toBe(false);
  draft.mode = "fixed";
  expect(differs(card, draft)).toBe(true);
  expect(tuningOf(draft)).toEqual({ powerCap: null, fans: { mode: "fixed", percent: 70 }, gpuOffset: null, memOffset: null });
});

test("a point of the fan curve stays between its neighbors", () => {
  const points: FanPoint[] = [
    [30, 25],
    [50, 35],
    [85, 100],
  ];
  expect(movePoint(points, 1, 60.4, 41.6)[1]).toEqual([60, 42]);
  expect(movePoint(points, 1, 5, -20)[1]).toEqual([31, 0]);
  expect(movePoint(points, 2, 400, 400)[2]).toEqual([100, 100]);
  expect(points[1]).toEqual([50, 35]);
});
