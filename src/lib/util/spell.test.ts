import { expect, test } from "bun:test";
import { spell } from "./spell";

const games = ["L'écran", "ARC Raiders", "Counter-Strike 2", "Cyberpunk 2077", "Élite", "ELDEN RING"];

test("letters typed close together make a word", () => {
  let time = 0;
  const type = spell(() => time);
  expect(type("c", games, 0)).toBe(2);
  time += 200;
  expect(type("y", games, 2)).toBe(3);
  // a pause starts over
  time += 2_000;
  expect(type("a", games, 3)).toBe(1);
});

test("the same letter goes through what starts with it, accents or not", () => {
  let time = 0;
  const type = spell(() => (time += 100));
  expect(type("e", games, 0)).toBe(4);
  expect(type("e", games, 4)).toBe(5);
  expect(type("e", games, 5)).toBe(4);
});

test("numbers, and nothing that matches", () => {
  let time = 0;
  const type = spell(() => (time += 100));
  const rates = ["Sans limite", "30", "60", "117", "120", "144"];
  expect(type("1", rates, 0)).toBe(3);
  expect(type("4", rates, 3)).toBe(5);
  expect(spell()("z", rates, 0)).toBe(-1);
});
