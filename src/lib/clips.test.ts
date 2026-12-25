import { expect, test } from "bun:test";
import { gameOfClip } from "./clips";

test("a clip carries its game's name, without the time", () => {
  expect(gameOfClip("ARC Raiders 2026-10-21 21-30-05")).toBe("ARC Raiders");
  expect(gameOfClip("DayZ 2026-10-20 23-12-09 (2)")).toBe("DayZ");
  expect(gameOfClip("2026-10-20 23-12-09")).toBe("");
  expect(gameOfClip("Mon meilleur tir")).toBe("Mon meilleur tir");
});
