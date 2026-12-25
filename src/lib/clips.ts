// Clip files are named by the recorder (core/src/clips.rs, saved_name): the game,
// then when it was saved ("ARC Raiders 2026-10-21 21-30-05", maybe " (2)").

const STAMP = /\s*\d{4}-\d{2}-\d{2} \d{2}-\d{2}-\d{2}( \(\d+\))?$/;

/** Game of a clip, or the file's name if the player renamed it. Nothing when the
 * recorder didn't know the game. */
export const gameOfClip = (name: string): string => name.replace(STAMP, "").trim();
