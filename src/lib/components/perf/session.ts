import type { GameSession } from "$lib/api/types";
import { locale } from "$lib/i18n.svelte";

/** "18 oct., 21:04" from the log's "2026-10-18 21:04" (as is if it isn't one). */
export function playedAt(session: GameSession): string {
  const date = new Date(session.started.replace(" ", "T"));
  if (Number.isNaN(date.getTime())) return session.started;
  return date.toLocaleString(locale(), { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" });
}
