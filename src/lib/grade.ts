// What the settings do to a picture, for the previews of the Colors page: vibrance
// first, then the curves, like the screen.

import type { ColorAdjust } from "$lib/api/types";
import { applyChannel } from "$lib/color";

/** Writes `from` with the settings on into `to` (RGBA, same size). */
export function grade(from: Uint8ClampedArray, to: Uint8ClampedArray, adjust: ColorAdjust, vibrance: number): void {
  const curve = (channel: keyof Pick<ColorAdjust, "red" | "green" | "blue">) =>
    Uint8ClampedArray.from({ length: 256 }, (_, i) => applyChannel(adjust[channel], i / 255) * 255);
  const [red, green, blue] = [curve("red"), curve("green"), curve("blue")];
  const amount = vibrance / 50;
  const index = (value: number) => (value <= 0 ? 0 : value >= 255 ? 255 : Math.round(value));
  for (let i = 0; i < from.length; i += 4) {
    const [r, g, b] = [from[i], from[i + 1], from[i + 2]];
    const luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    to[i] = red[index(luma + (r - luma) * amount)];
    to[i + 1] = green[index(luma + (g - luma) * amount)];
    to[i + 2] = blue[index(luma + (b - luma) * amount)];
    to[i + 3] = from[i + 3];
  }
}
