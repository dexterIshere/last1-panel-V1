import type { GameSession } from "$lib/api/types";

/** Name of the game played, or its program's when the core doesn't know the game. */
export const nameOf = (session: GameSession): string => session.game?.name ?? session.program.replace(/\.exe$/i, "");
