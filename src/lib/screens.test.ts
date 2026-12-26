import { expect, test } from "bun:test";
import type { Output, OutputChange } from "$lib/api/types";
import { answer, atSize, changes, drop, neighbour, placeable, placed, places, positions, rates, rebase, sizes, step, tidied, tidy, together, toward, type Place } from "./screens";

const mode = (width: number, height: number, hz: number) => ({ width, height, refreshMhz: hz * 1000 });
const screen = (over: Partial<Output> = {}): Output => ({
  name: "DP-1",
  label: "Écran",
  enabled: true,
  primary: false,
  primaryByDefault: false,
  mirrorOf: null,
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

test("a scaled screen counts for the whole pixels it takes on the desktop", () => {
  const { screens } = places([screen({ scale: 1.25, currentMode: mode(1920, 1080, 60) }), screen({ name: "DP-2", position: { x: 1536, y: 0 }, scale: 1.5 })]);
  expect(screens.map((s) => [s.width, s.height])).toEqual([
    [1536, 864],
    [1707, 960],
  ]);
});

test("a setting not applied yet outlives a move, and isn't applied by it", () => {
  const before = screen();
  const draft = { ...before, currentMode: mode(2560, 1440, 280), scale: 1.25 };
  const now = { ...before, position: { x: 1080, y: 0 }, primary: true };
  expect(rebase(before, draft, now)).toEqual({ ...now, currentMode: mode(2560, 1440, 280), scale: 1.25 });
  expect(changes(now, rebase(before, draft, now))).toEqual({ name: "DP-1", mode: mode(2560, 1440, 280), scale: 1.25 });
  // nothing waiting: the screen as it is
  expect(rebase(before, structuredClone(before), now)).toEqual(now);
});

test("several moves in a row: the last place and the last main screen win", () => {
  const wishes = [
    { name: "DP-1", primary: true },
    { name: "DP-1", position: { x: 0, y: 0 } },
    { name: "DP-2", position: { x: 2560, y: 0 } },
    { name: "DP-2", primary: true },
    { name: "DP-1", position: { x: 1080, y: 0 } },
    { name: "DP-2", position: { x: 0, y: 0 } },
  ];
  expect(together(wishes)).toEqual([
    { name: "DP-1", position: { x: 1080, y: 0 } },
    { name: "DP-2", position: { x: 0, y: 0 }, primary: true },
  ]);
  const now = placed([screen({ primary: true }), screen({ name: "DP-2" })], wishes);
  expect(now.map((o) => [o.position.x, o.primary])).toEqual([
    [1080, false],
    [0, true],
  ]);
});

test("a screen doubling another has no place: drawn on the right, never sent", () => {
  const desk = [screen(), screen({ name: "DP-2", position: { x: 2560, y: 0 } }), screen({ name: "HDMI-A-1", mirrorOf: "DP-1" })];
  expect(desk.map(placeable)).toEqual([true, true, false]);
  expect(places(desk).screens.map((p) => [p.name, p.x])).toEqual([["DP-1", 0], ["DP-2", 2560], ["HDMI-A-1", 5120]]);
  const lit = places(desk.filter(placeable)).screens;
  expect(positions(lit, drop(lit, "DP-2", { x: -2000, y: 0 }, 0))?.map((c) => c.name).sort()).toEqual(["DP-1", "DP-2"]);
});

test("nobody picked the main screen: moving one doesn't pick it, clicking does", () => {
  const desk = [screen({ primary: true, primaryByDefault: true }), screen({ name: "DP-2" })];
  const said = (wishes: OutputChange[]) => placed(desk, wishes).map((o) => [o.primary, o.primaryByDefault]);
  expect(said([{ name: "DP-2", position: { x: 0, y: 0 } }])).toEqual([[true, true], [false, false]]);
  // the default one can be picked too
  expect(said([{ name: "DP-1", primary: true }])).toEqual([[true, false], [false, false]]);
  expect(said([{ name: "DP-2", primary: true }])).toEqual([[false, false], [true, false]]);
});

// The desk

const at = (name: string, x: number, y: number, width: number, height: number): Place => ({ name, x, y, width, height });
/** Where they all end up once let go, as the core is told. */
const asked = (desk: Place[], name: string, x: number, y: number, magnet = 64) =>
  Object.fromEntries((positions(desk, drop(desk, name, { x, y }, magnet)) ?? []).map((c) => [c.name, [c.position!.x, c.position!.y]]));

/** A DELL P2422H turned on its side, a P2710S on its right. */
const duo = [at("DELL", 0, 0, 1080, 1920), at("P2710S", 1080, 0, 2560, 1440)];
const trio = [at("A", 0, 0, 1920, 1080), at("B", 1920, 0, 2560, 1440), at("C", 4480, 0, 1920, 1080)];

test("one gesture swaps two screens, whichever is moved", () => {
  const swapped = { P2710S: [0, 0], DELL: [2560, 0] };
  expect(asked(duo, "P2710S", 0, 0)).toEqual(swapped);
  expect(asked(duo, "DELL", 2560, 0)).toEqual(swapped);
  // dropped on the other, or far beyond, with a hand that shakes
  expect(asked(duo, "P2710S", 500, -40)).toEqual(swapped);
  expect(asked(duo, "P2710S", 100, 150)).toEqual(swapped);
  expect(asked(duo, "P2710S", -3000, 30)).toEqual(swapped);
  expect(asked(duo, "DELL", 980, 50)).toEqual(swapped);
  expect(asked(duo, "DELL", 9000, 0)).toEqual(swapped);
});

test("put back where it was: nothing to ask", () => {
  expect(positions(duo, drop(duo, "P2710S", { x: 1080, y: 0 }, 64))).toBeNull();
  expect(positions(duo, drop(duo, "P2710S", { x: 1250, y: 40 }, 64))).toBeNull();
  expect(positions(duo, drop(duo, "DELL", { x: -400, y: 0 }, 64))).toBeNull();
});

test("a portrait next to a landscape: top, middle, bottom, or anywhere between", () => {
  expect(asked(duo, "P2710S", 1100, 225)).toEqual({ DELL: [0, 0], P2710S: [1080, 240] });
  expect(asked(duo, "P2710S", 1100, 500)).toEqual({ DELL: [0, 0], P2710S: [1080, 480] });
  expect(asked(duo, "P2710S", 1100, 333)).toEqual({ DELL: [0, 0], P2710S: [1080, 333] });
  // higher than the other: never under 0
  expect(asked(duo, "P2710S", 1100, -300)).toEqual({ DELL: [0, 300], P2710S: [1080, 0] });
});

test("a screen goes above or under the other too", () => {
  expect(asked(duo, "P2710S", 0, -1300)).toEqual({ P2710S: [0, 0], DELL: [0, 1440] });
  expect(asked(duo, "DELL", 1800, 1300)).toEqual({ P2710S: [0, 0], DELL: [740, 1440] });
  const stack = [at("A", 0, 0, 1920, 1080), at("B", 0, 1080, 1920, 1080)];
  expect(asked(stack, "A", 0, 1000)).toEqual({ B: [0, 0], A: [0, 1080] });
  expect(asked(stack, "A", 1900, 1040)).toEqual({ B: [0, 0], A: [1920, 0] });
});

test("three screens: the others make room, and the hole closes", () => {
  expect(asked(trio, "C", 0, 0)).toEqual({ C: [0, 0], A: [1920, 0], B: [3840, 0] });
  expect(asked(trio, "C", 2000, 0)).toEqual({ A: [0, 0], C: [1920, 0], B: [3840, 0] });
  expect(asked(trio, "A", 2700, 0)).toEqual({ B: [0, 0], A: [2560, 0], C: [4480, 0] });
  // the middle one goes above: the two others meet
  expect(asked(trio, "B", 1920, -1300)).toEqual({ B: [640, 0], A: [0, 1440], C: [1920, 1440] });
});

test("a 125% screen sticks to the pixel", () => {
  const { screens } = places([screen({ scale: 1.25, currentMode: mode(1920, 1080, 60) }), screen({ name: "DP-2", position: { x: 1536, y: 0 }, scale: 1.5 })]);
  expect(asked(screens, "DP-2", 0, 0)).toEqual({ "DP-2": [0, 0], "DP-1": [1707, 0] });
});

test("a desk with a gap, or a screen on top of another, is put right", () => {
  const gap = [at("A", 0, 0, 1920, 1080), at("C", 4480, 0, 1920, 1080), at("D", 4480, 1080, 1920, 1080)];
  expect(tidy(gap)).toEqual([at("A", 0, 0, 1920, 1080), at("C", 1920, 0, 1920, 1080), at("D", 1920, 1080, 1920, 1080)]);
  const piled = [at("A", 0, 0, 1920, 1080), at("B", 0, 0, 1920, 1080)];
  expect(tidied(piled)).toBe(false);
  expect(tidied(tidy(piled))).toBe(true);
  expect(tidied(drop(piled, "B", { x: 0, y: 0 }))).toBe(true);
});

test("the keyboard moves a screen one place at a time", () => {
  const go = (desk: Place[], name: string, way: "left" | "right" | "up" | "down") => {
    const next = step(desk, name, way);
    return next && Object.fromEntries((positions(desk, next) ?? []).map((c) => [c.name, [c.position!.x, c.position!.y]]));
  };
  expect(go(duo, "P2710S", "left")).toEqual({ P2710S: [0, 0], DELL: [2560, 0] });
  expect(go(duo, "P2710S", "right")).toBeNull();
  expect(go(duo, "P2710S", "down")).toEqual({ DELL: [0, 0], P2710S: [1080, 240] });
  expect(go(duo, "P2710S", "up")).toEqual({ P2710S: [0, 0], DELL: [0, 1440] });
  expect(go(trio, "C", "left")).toEqual({ A: [0, 0], C: [1920, 0], B: [3840, 0] });
  expect(neighbour(duo, "P2710S")).toEqual({ name: "DELL", way: "right" });
  expect(neighbour([duo[0]], "DELL")).toBeNull();
});

test("arrows go to the screen on that side, wherever it is in the list", () => {
  const swapped = [at("DELL", 2560, 0, 1080, 1920), at("P2710S", 0, 0, 2560, 1440)];
  expect(toward(duo, "DELL", "right")).toBe("P2710S");
  expect(toward(duo, "DELL", "left")).toBeNull();
  expect(toward(swapped, "DELL", "left")).toBe("P2710S");
  expect(toward(trio, "A", "right")).toBe("B");
});

/** Checked on its own, without the code being tested: no two screens on the same spot, and
 * the pointer reaches them all from the first. */
function sound(desk: Place[]): boolean {
  const meet = (a: Place, b: Place, x: number, y: number) =>
    a.x < b.x + b.width + x && b.x < a.x + a.width + x && a.y < b.y + b.height + y && b.y < a.y + a.height + y;
  if (desk.some((a, i) => desk.slice(i + 1).some((b) => meet(a, b, 0, 0)))) return false;
  const reached = new Set([desk[0]]);
  for (const from of reached) for (const to of desk) if (meet(from, to, 1, 0) || meet(from, to, 0, 1)) reached.add(to);
  return reached.size === desk.length;
}

test("wherever it's let go: no screen on another, no gap, nothing under 0", () => {
  // the same draw every time (mulberry32)
  let seed = 2710;
  const draw = (below: number) => {
    seed = (seed + 0x6d2b79f5) | 0;
    let n = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    n = (n + Math.imul(n ^ (n >>> 7), 61 | n)) ^ n;
    return (((n ^ (n >>> 14)) >>> 0) / 2 ** 32) * below;
  };
  const pick = <T>(list: T[]) => list[Math.floor(draw(list.length))];
  const MODES = [mode(1920, 1080, 60), mode(2560, 1440, 144), mode(3840, 2160, 60), mode(3440, 1440, 100), mode(1280, 1024, 75), mode(1366, 768, 60)];

  for (let round = 0; round < 400; round++) {
    const count = 2 + Math.floor(draw(4));
    let desk = tidy(
      places(
        Array.from({ length: count }, (_, i) =>
          screen({
            name: `DP-${i}`,
            currentMode: pick(MODES),
            scale: pick([1, 1.25, 1.5, 1.75, 2]),
            rotation: pick(["normal", "left", "right", "inverted"]),
            position: { x: Math.round(draw(8000) - 4000), y: Math.round(draw(4000) - 2000) },
          }),
        ),
      ).screens,
    );
    expect(sound(desk)).toBe(true);
    // one gesture after another, from wherever the last one left the desk
    for (let gesture = 0; gesture < 12; gesture++) {
      const held = pick(desk);
      const next =
        gesture % 4 === 3
          ? (step(desk, held.name, pick(["left", "right", "up", "down"])) ?? desk)
          : drop(desk, held.name, { x: draw(16_000) - 6000, y: draw(10_000) - 4000 }, draw(200));
      expect(next.length).toBe(count);
      expect(sound(next)).toBe(true);
      const asks = positions(desk, next);
      for (const { position } of asks ?? []) {
        expect(Number.isInteger(position!.x) && Number.isInteger(position!.y)).toBe(true);
        expect(position!.x >= 0 && position!.y >= 0).toBe(true);
      }
      if (asks) {
        expect(Math.min(...asks.map((c) => c.position!.x))).toBe(0);
        expect(Math.min(...asks.map((c) => c.position!.y))).toBe(0);
        desk = desk.map((p) => ({ ...p, ...asks.find((c) => c.name === p.name)!.position! }));
        expect(sound(desk)).toBe(true);
      }
    }
  }
});
