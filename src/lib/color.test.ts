import { expect, test } from "bun:test";
import { neutralAdjust, ownChannels, resolve, sameColors, sliders } from "./color";

test("Cancel / Apply shows up only while the screen and the sliders differ", () => {
  const screen = resolve(sliders(neutralAdjust()));
  const moved = sliders(screen);
  moved.all.gamma = 1.4;
  expect(sameColors(resolve(moved), screen)).toBe(false);
  // back where it was: nothing to apply, no bar
  moved.all.gamma = 1;
  expect(sameColors(resolve(moved), screen)).toBe(true);
});

test("one color set apart counts as a change, and follows the rest again once reset", () => {
  const screen = resolve(sliders(neutralAdjust()));
  const next = sliders(screen);
  next.own.blue.brightness = 60;
  const blue = resolve(next);
  expect(ownChannels(sliders(blue))).toEqual(["blue"]);
  expect(sameColors(blue, screen)).toBe(false);
  next.own.blue.brightness = 50;
  expect(sameColors(resolve(next), screen)).toBe(true);
});
