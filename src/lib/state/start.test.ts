import { expect, test } from "bun:test";
import type { SystemInfo } from "$lib/api/types";
import type { Lang } from "$lib/i18n.svelte";
import { start } from "./start";

/** A core on a French system, whose sentences follow the language it was given. */
function core(refuses = false) {
  let lang: Lang = "fr";
  const asked: string[] = [];
  return {
    asked,
    setLanguage: (picked: Lang) => {
      asked.push(`language ${picked}`);
      if (refuses) return Promise.reject(new Error("no"));
      lang = picked;
      return Promise.resolve();
    },
    systemInfo: () => {
      asked.push("system");
      const readOnly = lang === "en" ? "Read-only settings." : "Réglages en lecture seule.";
      return Promise.resolve({ lang, features: { readOnly } } as SystemInfo);
    },
  };
}

test("the language picked goes first: the first sentences come in it", async () => {
  const pc = core();
  const { system, lang } = await start("en", pc);
  expect(pc.asked).toEqual(["language en", "system"]);
  expect(system.features?.readOnly).toBe("Read-only settings.");
  expect(lang).toBe("en");
});

test("nothing picked: the language of the PC, nothing sent", async () => {
  const pc = core();
  expect((await start(null, pc)).lang).toBe("fr");
  expect(pc.asked).toEqual(["system"]);
});

test("a language that doesn't get through doesn't stop the window", async () => {
  const { system, lang } = await start("en", core(true));
  expect(lang).toBe("en");
  expect(system.lang).toBe("fr");
});
