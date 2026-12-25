// What the window asks first, in order.

import type { SystemInfo } from "$lib/api/types";
import type { Lang } from "$lib/i18n.svelte";

interface Core {
  setLanguage: (lang: Lang) => Promise<unknown>;
  systemInfo: () => Promise<SystemInfo>;
}

/** The language picked in the window goes to the core before anything is read: the PC's
 * description already holds sentences, and so do errors. Nothing picked: the core's own. */
export async function start(saved: Lang | null, core: Core): Promise<{ system: SystemInfo; lang: Lang }> {
  // a language that didn't get through is no reason not to read the PC
  if (saved) await core.setLanguage(saved).catch(() => undefined);
  const system = await core.systemInfo();
  return { system, lang: saved ?? system.lang };
}
