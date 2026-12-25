import { expect, test } from "bun:test";
import type { Lang } from "$lib/i18n.svelte";
import { speak, spoken } from "./spoken";

const settled = () => new Promise((resolve) => setTimeout(resolve, 0));

/** A core that answers in its language when it's told to. */
function core() {
  let lang: Lang = "fr";
  const answers: (() => void)[] = [];
  return {
    setLanguage: (picked: Lang) => Promise.resolve(void (lang = picked)),
    reason: () => {
      const said = lang === "en" ? "Read-only settings." : "Réglages en lecture seule.";
      return new Promise<string>((resolve) => answers.push(() => resolve(said)));
    },
    async answer() {
      answers.shift()?.();
      await settled();
    },
  };
}

test("another language: the page on screen reads its sentences again", async () => {
  const pc = core();
  let shown = "";
  const asked: boolean[] = [];
  const stop = spoken(async (again) => {
    asked.push(again);
    shown = await pc.reason();
  });
  await pc.answer();
  expect(shown).toBe("Réglages en lecture seule.");
  await speak("en", pc.setLanguage);
  await pc.answer();
  expect(shown).toBe("Read-only settings.");
  expect(asked).toEqual([false, true]);
  stop();
});

test("changed in the middle of a read: the last word is in the new language", async () => {
  const pc = core();
  let shown = "";
  const stop = spoken(async () => (shown = await pc.reason()));
  // twice before the first answer: one more read is enough
  await speak("en", pc.setLanguage);
  await speak("en", pc.setLanguage);
  await pc.answer();
  await pc.answer();
  expect(shown).toBe("Read-only settings.");
  await pc.answer();
  expect(shown).toBe("Read-only settings.");
  stop();
});

test("a page that closed reads nothing anymore, and a failed read stops nothing", async () => {
  let reads = 0;
  const stop = spoken(() => {
    reads++;
    throw new Error("no");
  });
  await speak("en", () => Promise.reject(new Error("no")));
  await settled();
  expect(reads).toBe(2);
  stop();
  await speak("fr", () => Promise.resolve());
  await settled();
  expect(reads).toBe(2);
});
