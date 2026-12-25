import { expect, test } from "bun:test";
import type { Game, GamesSettings, Output } from "./api/types";
import { EMPTY, gameOf, vrrCap, withChange } from "./games";

const settings = (): GamesSettings => ({ global: { ...EMPTY }, perGame: {} });

test("a game only keeps what it changes, and is forgotten once back to all games", () => {
  const start = settings();
  const changed = withChange(start, 570, "fpsLimit", 141);
  expect(changed.perGame["570"]).toEqual({ ...EMPTY, fpsLimit: 141 });
  expect(changed.global).toEqual(EMPTY);
  expect(start.perGame).toEqual({});
  expect(withChange(changed, 570, "fpsLimit", null).perGame).toEqual({});
});

test("settings of all games leave each game's own alone", () => {
  const one = withChange(settings(), 570, "hdr", false);
  const all = withChange(one, "all", "hdr", true);
  expect(all.global.hdr).toBe(true);
  expect(all.perGame["570"].hdr).toBe(false);
});

const screen = (refreshMhz: number, over: Partial<Output> = {}): Output => ({
  name: "DP-1",
  label: "",
  enabled: true,
  primary: true,
  modes: [],
  currentMode: { width: 2560, height: 1440, refreshMhz },
  preferredMode: null,
  position: { x: 0, y: 0 },
  scale: 1,
  rotation: "normal",
  vrr: "fullscreen",
  hdr: null,
  bitDepth: null,
  iccProfile: null,
  ...over,
});

test("the advised cap is 3 below a screen with G-SYNC or FreeSync on", () => {
  expect(vrrCap([screen(143_998)])).toBe(141);
  expect(vrrCap([screen(143_998, { vrr: "never" })])).toBe(null);
  expect(vrrCap([screen(143_998, { vrr: null })])).toBe(null);
  expect(vrrCap([screen(59_940)])).toBe(null);
  expect(vrrCap([screen(119_880, { primary: false }), screen(164_998, { name: "DP-2" })])).toBe(162);
  expect(vrrCap([])).toBe(null);
});

test("a measured program is a game's only when the names are the same", () => {
  const game = (name: string, installDir = ""): Game => ({ appId: name.length, name, installDir, launchOptions: "", wrapped: true });
  const games = [game("Cyberpunk 2077"), game("ARC Raiders", "/steam/common/Arc Raiders"), game("Dota 2", "/x/dota 2 beta")];
  expect(gameOf("Cyberpunk2077.exe", games)?.name).toBe("Cyberpunk 2077");
  expect(gameOf("ArcRaiders-Win64-Shipping.exe", games)?.name).toBe("ARC Raiders");
  expect(gameOf("PioneerGame.exe", games)).toBe(null);
  expect(gameOf("dota", games)).toBe(null);
});
