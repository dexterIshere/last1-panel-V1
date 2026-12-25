import type { GameProfile } from "$lib/api/types";
import { t } from "$lib/i18n.svelte";

/** What was set in a profile, in a few words each (nothing left to the game). */
export function summary(profile: GameProfile, colors: { id: string; name: string }[]): string[] {
  const color = colors.find((c) => c.id === profile.colorProfile);
  return [
    profile.fpsLimit ? t(`${profile.fpsLimit} images par seconde`, `${profile.fpsLimit} frames per second`) : "",
    profile.lowLatency !== "app" ? t("faible latence", "low latency") : "",
    profile.vsync === "on" ? t("synchro verticale", "vertical sync") : "",
    profile.vsync === "off" ? t("sans synchro verticale", "no vertical sync") : "",
    profile.hdr ? "HDR" : "",
    color ? t(`couleurs ${color.name}`, `${color.name} colors`) : "",
    profile.overlay ? t("compteur à l'écran", "on-screen counter") : "",
    profile.anisotropic ? t(`filtrage ${profile.anisotropic}×`, `${profile.anisotropic}× filtering`) : "",
    profile.dlssLatest ? t("dernier DLSS", "latest DLSS") : "",
    profile.smoothMotion ? "Smooth Motion" : "",
    profile.frameGeneration ? t("génération d'images", "frame generation") : "",
  ].filter(Boolean);
}
