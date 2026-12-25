// UI language: the system's (system_info), or the one picked in the sidebar,
// kept for next launches. French for a French system, English otherwise
// (same as last1.fun and go-to-linux).

export type Lang = "fr" | "en";

const STORAGE_KEY = "last1-panel-lang";

export const isLang = (value: unknown): value is Lang => value === "fr" || value === "en";

export function savedLang(): Lang | null {
  try {
    const value = localStorage.getItem(STORAGE_KEY);
    return isLang(value) ? value : null;
  } catch {
    return null;
  }
}

/** Language of the very first frame, before the core answers (system_info): the
 * player's choice, otherwise the session's own language. */
function firstLang(): Lang {
  const saved = savedLang();
  if (saved) return saved;
  return typeof navigator !== "undefined" && !navigator.language.toLowerCase().startsWith("fr") ? "en" : "fr";
}

class I18n {
  lang = $state<Lang>(firstLang());
}

export const i18n = new I18n();

/** The text in the UI language. */
export const t = (fr: string, en: string): string => (i18n.lang === "en" ? en : fr);

/** Locale for numbers (Intl). */
export const locale = (): string => (i18n.lang === "en" ? "en-US" : "fr-FR");

export function saveLang(lang: Lang): void {
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    // couldn't save it, the system language comes back next launch
  }
}

/** Number in the UI language (1,25 or 1.25). */
export function num(value: number, digits = 0): string {
  return value.toLocaleString(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits });
}

/** "45 %" in French, "45%" in English. */
export const percent = (value: number): string => `${num(value)}${t("\u00a0", "")}%`;
