// Arrow keys between the tiles of a grid, or the buttons of a row: the nearest one
// on that side. Works from what's on screen, whatever the number of columns.

export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

const KEYS = ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"] as const;
export type Arrow = (typeof KEYS)[number];

/** Index of the box reached from `from`, or -1 at the edge. */
export function next(boxes: Box[], from: number, key: Arrow): number {
  const here = boxes[from];
  if (!here) return -1;
  const x = here.x + here.width / 2;
  const y = here.y + here.height / 2;

  if (key === "ArrowLeft" || key === "ArrowRight") {
    // reading order: the end of a line goes on to the next one
    const at = from + (key === "ArrowRight" ? 1 : -1);
    return at >= 0 && at < boxes.length ? at : -1;
  }

  const side = key === "ArrowDown" ? 1 : -1;
  let best = -1;
  let score = Infinity;
  boxes.forEach((box, i) => {
    const dy = (box.y + box.height / 2 - y) * side;
    if (i === from || dy <= Math.min(here.height, box.height) / 2) return;
    // the nearest line first, then the nearest column in it
    const cost = dy * 10_000 + Math.abs(box.x + box.width / 2 - x);
    if (cost < score) {
      score = cost;
      best = i;
    }
  });
  return best;
}

/** Svelte action: arrows move the focus between the elements matching `selector`. */
export function arrows(node: HTMLElement, selector = "[data-tile]") {
  function keydown(event: KeyboardEvent) {
    const key = KEYS.find((k) => k === event.key);
    if (!key || event.ctrlKey || event.altKey || event.metaKey) return;
    const items = [...node.querySelectorAll<HTMLElement>(selector)].filter((item) => item.offsetParent !== null);
    const from = items.findIndex((item) => item === document.activeElement);
    if (from < 0) return;
    const to = next(items.map((item) => item.getBoundingClientRect()), from, key);
    if (to < 0) return;
    event.preventDefault();
    event.stopPropagation();
    items[to].focus();
    items[to].scrollIntoView({ block: "nearest" });
  }
  node.addEventListener("keydown", keydown);
  return { destroy: () => node.removeEventListener("keydown", keydown) };
}
