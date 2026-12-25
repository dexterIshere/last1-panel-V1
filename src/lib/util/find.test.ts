import { expect, test } from "bun:test";
import { find, same } from "./find";

const games = ["Pokémon", "Cyberpunk 2077", "ELDEN RING", "Path of Exile 2"];
const search = (query: string, list = games) => find(list, query, (name) => name);

test("accents, case and word order don't matter", () => {
  expect(search("pokemon").items).toEqual(["Pokémon"]);
  expect(search("ring eld").items).toEqual(["ELDEN RING"]);
  expect(search("  ").items).toEqual(games);
});

test("nothing found isn't an empty library", () => {
  expect(search("zelda")).toEqual({ items: [], empty: "search" });
  expect(search("zelda", [])).toEqual({ items: [], empty: "list" });
  expect(search("", [])).toEqual({ items: [], empty: "list" });
  expect(search("exile").empty).toBe(null);
});

test("a change undone is no change", () => {
  const saved = { mode: { width: 2560 }, hdr: false };
  const draft = structuredClone(saved);
  expect(same(draft, saved)).toBe(true);
  draft.hdr = true;
  expect(same(draft, saved)).toBe(false);
  draft.hdr = false;
  expect(same(draft, saved)).toBe(true);
});
