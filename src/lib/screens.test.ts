import { expect, test } from "bun:test";
import type { Output } from "$lib/api/types";
import { answer, atSize, changes, places, rates, sizes } from "./screens";

const mode = (width: number, height: number, hz: number) => ({ width, height, refreshMhz: hz * 1000 });
const screen = (over: Partial<Output> = {}): Output => ({
  name: "DP-1",
  label: "Écran",
  enabled: true,
  primary: false,
  modes: [mode(1920, 1080, 60), mode(2560, 1440, 144), mode(2560, 1440, 280), mode(1920, 1080, 240)],
  currentMode: mode(2560, 1440, 144),
  preferredMode: mode(2560, 1440, 144),
  position: { x: 0, y: 0 },
  scale: 1,
  rotation: "normal",
  vrr: "never",
  hdr: null,
  bitDepth: null,
  iccProfile: null,
  ...over,
});

test("the best comes first", () => {
  expect(sizes(screen()).map((m) => m.width)).toEqual([2560, 1920]);
  expect(rates(screen()).map((m) => m.refreshMhz)).toEqual([280_000, 144_000]);
});

test("another resolution keeps the closest rate", () => {
  expect(atSize(screen(), "1920x1080")?.refreshMhz).toBe(60_000);
  expect(atSize(screen({ currentMode: mode(2560, 1440, 280) }), "1920x1080")?.refreshMhz).toBe(240_000);
  expect(atSize(screen(), "800x600")).toBeNull();
});

test("Cancel / Apply shows up only for a real change", () => {
  const now = screen();
  expect(changes(now, structuredClone(now))).toBeNull();
  expect(changes(now, { ...now, currentMode: mode(2560, 1440, 280) })).toEqual({ name: "DP-1", mode: mode(2560, 1440, 280) });
  // back to the rate it had: the bar goes away
  expect(changes(now, { ...now, currentMode: mode(2560, 1440, 144) })).toBeNull();
});

test("Keep: the screens as the core gives them back", async () => {
  const kept = [screen({ scale: 2 })];
  const read = () => Promise.reject(new Error("not read twice"));
  expect(await answer(true, () => Promise.resolve(kept), read)).toEqual({ outputs: kept, refused: null });
});

test("Keep, too late: the sentence as it is, and the screens read again", async () => {
  const late = "Trop tard : l'écran est revenu à son réglage d'avant.";
  const now = [screen()];
  expect(await answer(true, () => Promise.reject(late), () => Promise.resolve(now))).toEqual({ outputs: now, refused: late });
  // not even readable: the sentence still shows
  expect(await answer(true, () => Promise.reject(late), () => Promise.reject("gone"))).toEqual({ outputs: null, refused: late });
});

test("screens stand where the desktop puts them, the off ones on the right", () => {
  const { width, height, screens } = places([
    screen({ position: { x: 0, y: 0 } }),
    screen({ name: "DP-2", position: { x: -1080, y: -200 }, rotation: "left", currentMode: mode(1920, 1080, 60) }),
    screen({ name: "DP-3", enabled: false }),
  ]);
  expect(screens).toEqual([
    { name: "DP-1", x: 1080, y: 200, width: 2560, height: 1440 },
    { name: "DP-2", x: 0, y: 0, width: 1080, height: 1920 },
    { name: "DP-3", x: 3640, y: 0, width: 2560, height: 1440 },
  ]);
  expect([width, height]).toEqual([6200, 1920]);
});
