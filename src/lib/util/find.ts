// Search in a list of names: accents and case don't count, several words can come
// in any order. An empty result says whether there was anything to search at all.

export const plain = (text: string): string =>
  text
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLowerCase()
    .trim();

export interface Found<T> {
  items: T[];
  /** Nothing to show: the list itself is empty, or the search finds nothing. */
  empty: "list" | "search" | null;
}

export function find<T>(list: T[], query: string, name: (item: T) => string): Found<T> {
  const words = plain(query).split(/\s+/).filter(Boolean);
  const items = words.length === 0 ? list : list.filter((item) => words.every((word) => plain(name(item)).includes(word)));
  return { items, empty: items.length > 0 ? null : list.length === 0 ? "list" : "search" };
}

/** Same value, whatever the objects (settings read back, then edited). */
export const same = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);

/** A key typed outside a field: it goes to the page's search. */
export function typed(event: KeyboardEvent): boolean {
  if (event.key.length !== 1 || event.key === " " || event.ctrlKey || event.altKey || event.metaKey || event.defaultPrevented) return false;
  const target = event.target;
  return !(target instanceof HTMLElement && target.closest("input, select, textarea, dialog"));
}
