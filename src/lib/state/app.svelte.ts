// window state: the PC (system_info), current page, language

import { api, errorMessage } from "$lib/api/ipc";
import type { Gpu, SystemInfo } from "$lib/api/types";
import { i18n, saveLang, savedLang, t, type Lang } from "$lib/i18n.svelte";
import { speak, spoken } from "./spoken";
import { start } from "./start";

export type Section = "colors" | "display" | "mouse" | "gpu" | "games" | "clips" | "perf";

class App {
  system = $state<SystemInfo | null>(null);
  section = $state<Section>("games");
  /** Game opened on the Games page: "all" for every game, null for the covers. */
  game = $state<number | "all" | null>(null);
  /** Startup error (the rest of the UI still works). */
  error = $state<string | null>(null);
  /** Newer version on last1.fun (AppImage install). */
  update = $state<string | null>(null);

  async init(): Promise<void> {
    try {
      const { system, lang } = await start(savedLang(), api);
      this.system = system;
      i18n.lang = lang;
      // "read-only settings" and the like are in there
      spoken(async (again) => {
        if (again) this.system = await api.systemInfo();
      });
      api.updateAvailable().then((version) => (this.update = version), () => undefined);
    } catch (error) {
      this.error = errorMessage(error);
    }
  }

  /** Page picked in the sidebar: it starts from its beginning. */
  open(section: Section): void {
    this.section = section;
    this.game = null;
  }

  async setLanguage(lang: Lang): Promise<void> {
    i18n.lang = lang;
    saveLang(lang);
    await speak(lang, api.setLanguage);
  }

  /** The games GPU, the one settings talk about (Reflex, G-SYNC...) however
   * many cards the PC has. */
  get gamesGpu(): Gpu | null {
    return this.system?.gpus.find((gpu) => gpu.games) ?? this.system?.gpus[0] ?? null;
  }

  /** Games GPU is NVIDIA. */
  get nvidia(): boolean {
    return this.gamesGpu?.vendor === "nvidia";
  }

  /** Games GPU is AMD. */
  get amd(): boolean {
    return this.gamesGpu?.vendor === "amd";
  }

  /** The vendor's name for VRR. */
  get vrrName(): string {
    return this.nvidia ? "G-SYNC" : this.amd ? "FreeSync" : "VRR";
  }

  /** The player's desktop, by name. */
  get desktop(): string {
    const desktop = this.system?.desktop;
    return desktop === "hyprland" ? "Hyprland" : desktop === "plasma" ? "KDE Plasma" : t("Bureau non pris en charge", "Unsupported desktop");
  }
}

export const app = new App();
