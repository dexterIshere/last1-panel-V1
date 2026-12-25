// Sentences the core wrote (reasons, advice, reports): said again once the window speaks
// another language.

import type { Lang } from "$lib/i18n.svelte";

const readers = new Set<() => void>();

/** Reads now, then again each time the language changes. One read at a time: a change in
 * the middle of one reads again after it, so an answer in the old language never lands on
 * top of the new one. Returns how to stop, to give back to onMount. */
export function spoken(read: (again: boolean) => unknown): () => void {
  let reading = false;
  let asked = false;
  let stopped = false;

  async function run(again: boolean) {
    if (reading) {
      asked = true;
      return;
    }
    reading = true;
    try {
      await read(again);
    } catch {
      // the page shows its own errors
    }
    reading = false;
    if (asked && !stopped) {
      asked = false;
      void run(true);
    }
  }

  const reader = () => void run(true);
  readers.add(reader);
  void run(false);
  return () => {
    stopped = true;
    readers.delete(reader);
  };
}

/** The core speaks this language from now on, and everything on screen is read again. */
export async function speak(lang: Lang, setLanguage: (lang: Lang) => Promise<unknown>): Promise<void> {
  await setLanguage(lang).catch(() => undefined);
  for (const reader of [...readers]) reader();
}
