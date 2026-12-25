// Size of a game's name on a cover we draw: as big as possible, and a word is never
// cut. The longest one has to fit on its line.

/** Largest size, and the width left between the margins, in hundredths of the cover. */
const LARGEST = 14;
const ROOM = 83;

/** Pieces a line can break between: words, after a hyphen, and any character of a
 * script written without spaces. */
export const pieces = (name: string): string[] =>
  name
    .toUpperCase()
    .replace(/([-\u2010\u2013\u2014])/gu, "$1 ")
    .replace(/([\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}ー])/gu, "$1 ")
    .split(/\s+/)
    .filter(Boolean);

/** Size in hundredths of the cover's width, from how wide each piece is (in em). */
export function fit(name: string, width: (piece: string) => number): number {
  const widest = Math.max(0, ...pieces(name).map(width));
  return widest > 0 ? Math.min(LARGEST, ROOM / widest) : LARGEST;
}

/** Without a canvas: the widest letters of the font everywhere, never too small a guess. */
export const guess = (piece: string): number => piece.length;
