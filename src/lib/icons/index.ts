// Icon family shared with the go-to-linux windows (linux/session/icons over
// there): 24 x 24, flat shapes with 45° cuts, `currentColor` and a lighter
// detail. Bundled with the UI, never fetched.

const files = import.meta.glob<string>("./*.svg", { query: "?raw", import: "default", eager: true });

export type IconName =
  | "alimentation" | "attention" | "bureau" | "cadenas" | "carte" | "chevron" | "clips" | "coche"
  | "compteur" | "copier" | "couleurs" | "croix" | "dossier" | "ecran" | "erreur"
  | "eteindre" | "fleche" | "fluide" | "frequence" | "hdr" | "horloge" | "info" | "jeux"
  | "latence" | "lecture" | "loupe" | "maj" | "memoire" | "menu" | "ouvrir"
  | "performances" | "plus" | "poubelle" | "processeur" | "puissance" | "redemarrer"
  | "reglages" | "relancer" | "retour" | "signal" | "souris" | "telecharger"
  | "temperature" | "tout" | "ventilateur";

/** SVG of an icon (our own files, safe to inline). */
export const icon = (name: IconName): string => files[`./${name}.svg`] ?? "";
