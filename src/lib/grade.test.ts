import { expect, test } from "bun:test";
import { neutralAdjust } from "./color";
import { grade } from "./grade";

const PIXELS = new Uint8ClampedArray([0, 0, 0, 255, 200, 90, 30, 255, 128, 128, 128, 255, 255, 255, 255, 255]);
const after = (adjust = neutralAdjust(), vibrance = 50) => {
  const to = new Uint8ClampedArray(PIXELS.length);
  grade(PIXELS, to, adjust, vibrance);
  return [...to];
};

test("default settings leave the picture as it is", () => {
  expect(after()).toEqual([...PIXELS]);
});

test("no vibrance: gray, and grays never move", () => {
  const [, , , , r, g, b] = after(neutralAdjust(), 0);
  expect(r).toBe(g);
  expect(g).toBe(b);
  expect(after(neutralAdjust(), 100).slice(8)).toEqual([...PIXELS.slice(8)]);
});

test("one channel's gamma opens its midtones only", () => {
  const adjust = neutralAdjust();
  adjust.red.gamma = 1.5;
  const gray = after(adjust).slice(8, 11);
  expect(gray[0] > 128).toBe(true);
  expect(gray.slice(1)).toEqual([128, 128]);
});
