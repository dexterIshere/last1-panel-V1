import { expect, test } from "bun:test";
import type { GamingMouse } from "$lib/api/types";
import { differs, dpiStops, draftOf } from "./mouse";

const choices = Array.from({ length: 512 }, (_, i) => 50 + i * 50);
const mouse: GamingMouse = {
  id: "m",
  name: "Souris",
  profile: "p0",
  stages: [400, 800, 1600].map((dpi, i) => ({ id: `r${i}`, dpi, active: i === 1 })),
  dpiChoices: choices,
  rate: 500,
  rateChoices: [125, 500, 1000],
};

test("Cancel / Apply shows up only when the mouse has something to receive", () => {
  const draft = draftOf(mouse);
  expect(draft).toEqual({ dpis: [400, 800, 1600], active: 1, rate: 500 });
  expect(differs(mouse, draft)).toBe(false);
  expect(differs(mouse, { ...draft, rate: 1000 })).toBe(true);
  expect(differs(mouse, { ...draft, dpis: [400, 850, 1600] })).toBe(true);
  expect(differs(mouse, { ...draft, dpis: [400, 800, 1600] })).toBe(false);
  expect(differs(mouse, undefined)).toBe(false);
});

test("the DPI slider has every usual value and few useless ones", () => {
  const stops = dpiStops(choices, 12_850);
  for (const dpi of [50, 400, 800, 1200, 1600, 3200, 12_850, 25_600]) expect(stops.includes(dpi)).toBe(true);
  expect(stops.length).toBeLessThanOrEqual(220);
  // a value the mouse doesn't list, but has
  expect(dpiStops([400, 800], 1000)).toEqual([400, 800, 1000]);
});
