// window state: the PC (system_info), current page, language

import { api, errorMessage } from "$lib/api/ipc";
import type { Gpu, Sharing, SystemInfo } from "$lib/api/types";
import { i18n, saveLang, savedLang, t, type Lang } from "$lib/i18n.svelte";

export type Section = "colors" | "display" | "mouse" | "gpu" | "games" | "clips" | "perf";

class App {
  system = $state<SystemInfo | null>(null);
  section = $state<Section>("colors");
  /** Startup error (the rest of the UI still works). */
  error = $state<string | null>(null);
  /** Newer version on last1.fun (AppImage install). */
  update = $state<string | null>(null);
  /** Performance report sharing (player's choice). */
  sharing = $state<Sharing | null>(null);

  async init(): Promise<void> {
    try {
      this.system = await api.systemInfo();
      i18n.lang = savedLang() ?? this.system.lang;
      await api.setLanguage(i18n.lang);
      api.updateAvailable().then((version) => (this.update = version), () => undefined);
      this.sharing = await api.sharing().catch(() => null);
    } catch (error) {
      this.error = errorMessage(error);
    }
  }

  async setLanguage(lang: Lang): Promise<void> {
    i18n.lang = lang;
    saveLang(lang);
    await api.setLanguage(lang).catch(() => undefined);
  }

  /** Player's answer about report sharing (saved, can be changed later). */
  async setSharing(enabled: boolean): Promise<void> {
    if (this.sharing) this.sharing = { ...this.sharing, asked: true, enabled };
    await api.setSharing(enabled);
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

  /** The vendor app Last1 Panel replaces. */
  get vendorPanel(): string {
    return this.amd ? t("le logiciel AMD (Adrenalin)", "the AMD Software (Adrenalin)") : t("le panneau NVIDIA", "the NVIDIA Control Panel");
  }
}

export const app = new App();
