import { expect, test } from "bun:test";
import type { GameSession } from "$lib/api/types";
import { nameOf } from "./name";

const session = (program: string, game?: GameSession["game"]) => ({ program, game }) as GameSession;

test("a match carries its game's name, not its program's", () => {
  expect(nameOf(session("PioneerGame.exe", { appId: 1808500, name: "ARC Raiders" }))).toBe("ARC Raiders");
});

test("a game the core doesn't know: the program, as before", () => {
  expect(nameOf(session("PioneerGame.exe", null))).toBe("PioneerGame");
  expect(nameOf(session("Game.EXE"))).toBe("Game");
  expect(nameOf(session("dota2"))).toBe("dota2");
});
