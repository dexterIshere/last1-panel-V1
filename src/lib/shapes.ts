// Shapes shared by the drawings (docs/DA.md in the go-to-linux repo).

/** Four-pointed pixel spark, 3 × 3 cells. */
export const SPARK = "M1 0h1v1h-1zM0 1h3v1h-3zM1 2h1v1h-1z";

/** Bands at 45° for a bottom-right corner, 62 × 62. */
export const BANDS =
  "M62 62 41 62 41 62 62 41 62 41zM38 62 18 62 18 62 30 50 50 50zM50 50 50 30 62 18 62 18 62 38zM57 20 57 10 62 5 62 5 62 15zM15 62 0 62 0 62 4.5 57.5 19.5 57.5z";

/** Rectangle with its top-left and bottom-right corners cut at 45°. */
export const cut = (x: number, y: number, w: number, h: number, c: number): string =>
  `M${x + c} ${y}H${x + w}V${y + h - c}L${x + w - c} ${y + h}H${x}V${y + c}Z`;
