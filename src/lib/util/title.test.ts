import { expect, test } from "bun:test";
import { fit, guess, pieces } from "./title";

test("a line only breaks between words, after a hyphen, or between signs", () => {
  expect(pieces("Counter-Strike 2")).toEqual(["COUNTER-", "STRIKE", "2"]);
  expect(pieces("Warhammer 40,000: Darktide")).toEqual(["WARHAMMER", "40,000:", "DARKTIDE"]);
  expect(pieces("黑神话:悟空")[0]).toBe("黑");
});

test("the longest word fits on its line, whatever the name", () => {
  for (const name of ["Cyberpunk 2077", "PLAYERUNKNOWN'S BATTLEGROUNDS", "Counter-Strike 2", "ファイナルファンタジーXVI", "R", ""]) {
    const size = fit(name, guess);
    for (const piece of pieces(name)) expect(guess(piece) * size).toBeLessThanOrEqual(83.001);
    expect(size).toBeLessThanOrEqual(14);
  }
});
