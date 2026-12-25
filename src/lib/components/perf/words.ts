// What the Performance page says of each check: a sentence without the name of any
// component, and one verb on the button. The core's own words (NTSync, zram...) stay
// in the details, where help can read them.

import type { GameSession, PerfCheck, PerfFix } from "$lib/api/types";
import type { IconName } from "$lib/icons";
import { t } from "$lib/i18n.svelte";

/** Icon, sentence (nothing: the core's title is plain enough), button. */
type Words = { icon: IconName; title?: string; button: string };

export function fixWords(kind: PerfFix): Words {
  const set = t("Régler", "Fix");
  const words: Record<PerfFix, () => Words> = {
    "low-latency": () => ({ icon: "latence", title: t("La faible latence retient vos jeux", "Low latency holds your games back"), button: set }),
    "install-mango-hud": () => ({ icon: "compteur", title: t("Vos parties ne sont pas mesurées", "Your games aren't measured"), button: t("Installer", "Install") }),
    "wrap-games": () => ({ icon: "jeux", title: t("Des jeux se lancent sans vos réglages", "Some games launch without your settings"), button: t("Activer", "Turn on") }),
    performance: () => ({ icon: "processeur", title: t("Le processeur tourne en économie", "The processor runs in power saving"), button: set }),
    ntsync: () => ({ icon: "processeur", title: t("Le processeur travaille trop en jeu", "The processor works too hard in games"), button: set }),
    "shader-cache": () => ({ icon: "fluide", title: t("Des saccades évitables en jeu", "Stutter you can avoid in games"), button: set }),
    "split-lock": () => ({ icon: "horloge", title: t("Certains jeux sont ralentis exprès", "Some games are slowed down on purpose"), button: set }),
    "x3d-cache": () => ({ icon: "processeur", title: t("Vos jeux tournent sur la mauvaise moitié du processeur", "Your games run on the wrong half of the processor"), button: set }),
    scheduler: () => ({ icon: "processeur", title: t("Un réglage du processeur fait perdre des images", "A processor setting costs frames"), button: set }),
    zram: () => ({ icon: "memoire", title: t("La mémoire déborde sur le disque", "Memory spills over to the disk"), button: set }),
    restart: () => ({ icon: "redemarrer", title: t("C'est prêt pour le prochain démarrage", "Ready for the next start"), button: t("Redémarrer", "Restart") }),
    "vulkan-driver": () => ({ icon: "carte", title: t("Il manque un pilote à la carte graphique", "The graphics card is missing a driver"), button: t("Installer", "Install") }),
    "system-update": () => ({ icon: "maj", button: t("Mettre à jour", "Update") }),
    "hyprland-lua": () => ({ icon: "bureau", title: t("Votre bureau n'utilise plus vos réglages", "Your desktop no longer uses your settings"), button: t("Reprendre", "Restore") }),
    "game-mode": () => ({ icon: "jeux", title: t("Vos jeux ne passent pas en premier", "Your games don't come first"), button: set }),
    "panel-self-refresh": () => ({ icon: "ecran", title: t("L'écran du portable peut se figer", "The laptop screen can freeze"), button: set }),
    "cpu-power-limit": () => ({ icon: "puissance", title: t("Le processeur est bridé", "The processor is held back"), button: t("Libérer", "Unlock") }),
    "gpu-power-max": () => ({ icon: "carte", button: t("Libérer", "Unlock") }),
    "razer-cooling": () => ({ icon: "ventilateur", title: t("Le portable chauffe en jeu", "The laptop heats up in games"), button: t("Refroidir", "Cool down") }),
    "game-textures": () => ({ icon: "memoire", button: t("Baisser d'un cran", "Lower one step") }),
  };
  // a fix a newer core knows and this page doesn't: its own title, a plain button
  return words[kind]?.() ?? { icon: "reglages", button: set };
}

/** Checks without a button whose title names a component. */
const BY_ID: Record<string, () => { icon: IconName; title: string }> = {
  ntsync: () => ({ icon: "processeur", title: t("Une aide pour vos jeux arrive avec la prochaine mise à jour", "Help for your games comes with the next update") }),
  rebar: () => ({ icon: "carte", title: t("Un réglage du BIOS freine la carte graphique", "A BIOS setting slows the graphics card down") }),
};

/** Icon and sentence of a check. `gpu`: several cards, the core says which one first. */
export function checkWords(check: PerfCheck): { icon: IconName; title: string; button: string | null } {
  const words = check.fix ? fixWords(check.fix) : check.level === "ok" ? undefined : BY_ID[check.id]?.();
  return { icon: words?.icon ?? "info", title: words?.title ?? check.title, button: check.fix ? fixWords(check.fix).button : null };
}

/** What held the game back: short enough to be read whole on a tile. */
export function limitWords(limit: GameSession["limit"]): string {
  return {
    gpu: t("Carte graphique à fond", "Graphics card maxed out"),
    cpu: t("Limité par le processeur", "Processor limit"),
    cap: t("Limite d'images atteinte", "Frame cap reached"),
    loading: t("Partie non mesurée", "Game not measured"),
    "?": "",
  }[limit];
}
