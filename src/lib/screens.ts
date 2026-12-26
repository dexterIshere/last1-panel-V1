// Screens: how they stand next to each other, what a draft changes, how a trial ends.

import type { Mode, Output, OutputChange } from "$lib/api/types";

export const sizeKey = (m: Mode): string => `${m.width}x${m.height}`;
const area = (m: Mode) => m.width * m.height;

/** Resolutions of a screen, the sharpest first. */
export const sizes = (output: Output): Mode[] =>
  [...new Map(output.modes.map((m) => [sizeKey(m), m])).values()].sort((a, b) => area(b) - area(a) || b.width - a.width);

/** Refresh rates at the current resolution, the smoothest first. */
export function rates(output: Output): Mode[] {
  const now = output.currentMode;
  if (!now) return [];
  const same = output.modes.filter((m) => sizeKey(m) === sizeKey(now));
  return [...new Map(same.map((m) => [m.refreshMhz, m])).values()].sort((a, b) => b.refreshMhz - a.refreshMhz);
}

/** The same screen at another resolution: same rate if it has it, the closest otherwise. */
export function atSize(output: Output, key: string): Mode | null {
  const rate = output.currentMode?.refreshMhz ?? 0;
  return output.modes
    .filter((m) => sizeKey(m) === key)
    .reduce<Mode | null>((best, m) => (best && Math.abs(best.refreshMhz - rate) <= Math.abs(m.refreshMhz - rate) ? best : m), null);
}

const sameMode = (a: Mode | null, b: Mode | null) => a?.width === b?.width && a?.height === b?.height && a?.refreshMhz === b?.refreshMhz;

/** What the draft changes on this screen, null when nothing does (no Cancel / Apply). */
export function changes(now: Output, draft: Output): OutputChange | null {
  const c: OutputChange = { name: draft.name };
  if (draft.enabled !== now.enabled) c.enabled = draft.enabled;
  if (draft.currentMode && !sameMode(draft.currentMode, now.currentMode)) c.mode = draft.currentMode;
  if (draft.scale !== now.scale) c.scale = draft.scale;
  if (draft.rotation !== now.rotation) c.rotation = draft.rotation;
  if (draft.vrr !== now.vrr && draft.vrr) c.vrr = draft.vrr;
  if (draft.hdr !== now.hdr && draft.hdr !== null) c.hdr = draft.hdr;
  if (draft.bitDepth !== now.bitDepth && draft.bitDepth !== null) c.bitDepth = draft.bitDepth;
  return Object.keys(c).length > 1 ? c : null;
}

/** What the player set on this screen and hasn't applied yet, carried over to the screen
 * as it is now: moving screens around loses nothing, and applies nothing. */
export function rebase(before: Output, draft: Output, now: Output): Output {
  const { mode, ...rest } = changes(before, draft) ?? { name: now.name };
  return { ...now, ...rest, currentMode: mode ?? now.currentMode };
}

/** The player's answer to a change on trial. Too late to keep it: the core's sentence as
 * it is, and the screens read again (they went back). */
export async function answer(
  keep: boolean,
  confirm: (keep: boolean) => Promise<Output[]>,
  read: () => Promise<Output[]>,
): Promise<{ outputs: Output[] | null; refused: unknown }> {
  try {
    return { outputs: await confirm(keep), refused: null };
  } catch (refused) {
    return { outputs: await read().catch(() => null), refused };
  }
}

export interface Place {
  name: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A screen's size on the desktop, once scaled and turned: whole pixels, rounded like the
 * core does (Output::logical_size). */
function box(o: Output): { width: number; height: number } {
  const mode = o.currentMode ?? o.preferredMode ?? o.modes[0] ?? { width: 1920, height: 1080 };
  const scale = o.scale > 0 ? o.scale : 1;
  const [width, height] = [Math.round(mode.width / scale), Math.round(mode.height / scale)];
  return o.rotation === "left" || o.rotation === "right" ? { width: height, height: width } : { width, height };
}

/** It has a place on the desk: lit, and not the double of another. */
export const placeable = (o: Output) => o.enabled && o.mirrorOf === null;

/** Where each screen stands, in the desktop's pixels from the top-left corner. Screens
 * that are off, or that double another, have no place: they go on the right. */
export function places(outputs: Output[]): { width: number; height: number; screens: Place[] } {
  const screens = home(outputs.filter(placeable).map((o) => ({ name: o.name, ...o.position, ...box(o) })));
  for (const o of outputs.filter((o) => !placeable(o))) {
    screens.push({ name: o.name, x: Math.max(0, ...screens.map((s) => s.x + s.width)), y: 0, ...box(o) });
  }
  return {
    width: Math.max(1, ...screens.map((s) => s.x + s.width)),
    height: Math.max(1, ...screens.map((s) => s.y + s.height)),
    screens,
  };
}

// Moving a screen on the drawing. Whatever the drop, screens end up side by side: never
// one on top of another, never a gap the pointer can't cross.

type Axis = "x" | "y";
/** One side of a screen: `after` is its right or its bottom. */
interface Side {
  axis: Axis;
  after: boolean;
}
export type Way = "left" | "right" | "up" | "down";

const SIDES: Side[] = [
  { axis: "x", after: true },
  { axis: "x", after: false },
  { axis: "y", after: true },
  { axis: "y", after: false },
];

const across = (axis: Axis): Axis => (axis === "x" ? "y" : "x");
const size = (p: Place, axis: Axis) => (axis === "x" ? p.width : p.height);
const end = (p: Place, axis: Axis) => p[axis] + size(p, axis);
const middle = (p: Place, axis: Axis) => p[axis] + size(p, axis) / 2;
const move = (p: Place, axis: Axis, by: number): Place => ({ ...p, [axis]: p[axis] + by });

/** Length two screens have in common along an axis: 0 or less when there's none. */
const common = (a: Place, b: Place, axis: Axis) => Math.min(end(a, axis), end(b, axis)) - Math.max(a[axis], b[axis]);
const overlap = (a: Place, b: Place) => common(a, b, "x") > 0 && common(a, b, "y") > 0;
/** The side of `to` that `a` is stuck to. */
const stuck = (a: Place, to: Place): Side | undefined =>
  SIDES.find(({ axis, after }) => common(a, to, across(axis)) > 0 && (after ? a[axis] === end(to, axis) : end(a, axis) === to[axis]));

/** Around all of them. */
function around(desk: Place[]): Place {
  const x = Math.min(...desk.map((p) => p.x));
  const y = Math.min(...desk.map((p) => p.y));
  return { name: "", x, y, width: Math.max(...desk.map((p) => end(p, "x"))) - x, height: Math.max(...desk.map((p) => end(p, "y"))) - y };
}

/** The same desk from its top-left corner: no negative position (XWayland clicks land
 * elsewhere). */
function home(desk: Place[]): Place[] {
  const { x, y } = around(desk);
  return desk.map((p) => ({ ...p, x: p.x - x, y: p.y - y }));
}

/** Screens stuck to one another, group by group. */
function groups(desk: Place[]): Place[][] {
  const left = [...desk];
  const all: Place[][] = [];
  while (left.length > 0) {
    const group = left.splice(0, 1);
    for (const p of group) {
      for (const other of left.filter((o) => stuck(o, p))) group.push(...left.splice(left.indexOf(other), 1));
    }
    all.push(group);
  }
  return all;
}

/** No screen on top of another, no gap. */
export const tidied = (desk: Place[]): boolean => !desk.some((a) => desk.some((b) => a !== b && overlap(a, b))) && groups(desk).length <= 1;

/** `held` against a side of `to`, as close as it gets to `wanted` along it without
 * touching `others`. Both share a quarter of an edge at least: a corner isn't enough for
 * the pointer to go through. */
function against(held: Place, to: Place, { axis, after }: Side, wanted: number, others: Place[] = []): Place | null {
  const along = across(axis);
  const grip = Math.ceil(Math.min(size(held, along), size(to, along)) / 4);
  const low = to[along] - size(held, along) + grip;
  const high = end(to, along) - grip;
  const at = after ? end(to, axis) : to[axis] - size(held, axis);
  return (
    [Math.min(high, Math.max(low, Math.round(wanted))), ...others.flatMap((o) => [o[along] - size(held, along), end(o, along)])]
      .filter((spot) => spot >= low && spot <= high)
      .map((spot) => ({ ...held, [axis]: at, [along]: spot }))
      .filter((p) => !others.some((o) => overlap(p, o)))
      .sort((a, b) => Math.abs(a[along] - wanted) - Math.abs(b[along] - wanted))[0] ?? null
  );
}

/** Slides a whole group until it sticks to the others, by the shortest way. */
function join(desk: Place[], group: Place[]): Place[] {
  let best = group;
  let least = Infinity;
  for (const to of desk) {
    for (const held of group) {
      for (const side of SIDES) {
        const spot = against(held, to, side, held[across(side.axis)])!;
        const [x, y] = [spot.x - held.x, spot.y - held.y];
        // side by side rather than one above the other
        const cost = Math.abs(x) + 2 * Math.abs(y);
        const moved = group.map((p) => ({ ...p, x: p.x + x, y: p.y + y }));
        if (cost < least && !moved.some((p) => desk.some((o) => overlap(p, o)))) [best, least] = [moved, cost];
      }
    }
  }
  return [...desk, ...best];
}

/** The same desk without its gaps, nor screens on top of one another. */
export function tidy(desk: Place[]): Place[] {
  const piled = desk.some((a) => desk.some((b) => a !== b && overlap(a, b)));
  const parts = piled ? desk.map((p) => [p]) : groups(desk);
  const from = (part: Place[]) => around(part).x + around(part).y;
  const [first = [], ...rest] = parts.sort((a, b) => from(a) - from(b));
  return rest.reduce(join, first);
}

/** The other screens once `held` is lifted: the hole it leaves closes, around the middle
 * of where they were. */
function without(desk: Place[], held: Place): Place[] {
  const others = desk.filter((p) => p.name !== held.name);
  if (others.length === 0) return [];
  const closed = tidy(others);
  const [was, now] = [around(others), around(closed)];
  const [x, y] = [Math.round(middle(was, "x") - middle(now, "x")), Math.round(middle(was, "y") - middle(now, "y"))];
  return closed.map((p) => ({ ...p, x: p.x + x, y: p.y + y }));
}

/** `held` put against a side of `to`, in the drawing's own coordinates. What's already
 * there makes room, and the whole stays in the middle of `frame`. */
function insert(others: Place[], held: Place, to: Place, side: Side, wanted: number, frame: Place): { desk: Place[]; spot: Place }[] {
  const { axis, after } = side;
  const beyond = others.filter((o) => (after ? o[axis] >= end(to, axis) : end(o, axis) <= to[axis]));
  const room = after ? size(held, axis) : -size(held, axis);
  return [[], beyond].flatMap((pushed, i) => {
    if (i > 0 && pushed.length === 0) return [];
    const still = others.filter((o) => !pushed.includes(o));
    const spot = against(held, to, side, wanted, still);
    if (!spot) return [];
    const desk = [...still, ...pushed.map((o) => move(o, axis, room)), spot];
    if (!tidied(desk)) return [];
    const by = Math.round(middle(frame, axis) - middle(around(desk), axis));
    return [{ desk: desk.map((p) => move(p, axis, by)), spot: move(spot, axis, by) }];
  });
}

/** How far from its place the player takes a screen before it leaves it: a third of the
 * way to the next one. */
const LEAVES = 2;

/** The desk if `name` is let go at `at`, in the drawing's own coordinates (may go under 0,
 * `positions` brings it back). Edges and middles closer than `magnet` line up. */
export function drop(desk: Place[], name: string, at: { x: number; y: number }, magnet = 0): Place[] {
  const held = desk.find((p) => p.name === name);
  const others = held ? without(desk, held) : [];
  if (!held || others.length === 0) return desk;
  const frame = around(desk);
  const hand = { ...held, ...at };
  const before = desk.flatMap((to) => {
    const side = to === held ? undefined : stuck(held, to);
    return side ? [{ name: to.name, ...side }] : [];
  });

  let best = desk;
  let least = Infinity;
  for (const to of others) {
    for (const side of SIDES) {
      const { axis, after } = side;
      const along = across(axis);
      // from beside to above (or back), only once its middle is past the other's edge
      const turns = before.length > 0 && !before.some((b) => b.axis === axis);
      if (turns && (after ? middle(hand, axis) < end(to, axis) : middle(hand, axis) > to[axis])) continue;
      // straight across, whatever the hand: it keeps its height
      const straight = Math.abs(at[along] - held[along]) * 4 < Math.abs(at[axis] - held[axis]);
      const lines = [held[along], to[along], middle(to, along) - size(held, along) / 2, end(to, along) - size(held, along)];
      const line = lines.sort((a, b) => Math.abs(a - at[along]) - Math.abs(b - at[along]))[0];
      const wanted = straight ? held[along] : Math.abs(line - at[along]) <= magnet ? line : at[along];
      const stays = before.some((b) => b.name === to.name && b.axis === axis && b.after === after);
      for (const { desk: next, spot } of insert(others, held, to, side, wanted, frame)) {
        const whole = around(next);
        const past = (at[axis] - spot[axis]) * (after ? 1 : -1);
        // at the edge of the desk, further out is still that place
        const edge = after ? end(spot, axis) === end(whole, axis) : spot[axis] === whole[axis];
        const away = edge && past > 0 ? 0 : past * (stays ? LEAVES : 1);
        const cost = Math.hypot(away, spot[along] - wanted) - (turns ? 1 : 0);
        if (cost < least) [best, least] = [next, cost];
      }
    }
  }
  return best;
}

/** One step with the keyboard: the closest other place on that side, lined up with a
 * neighbour. Null at the edge. */
export function step(desk: Place[], name: string, way: Way): Place[] | null {
  const held = desk.find((p) => p.name === name);
  const others = held ? without(desk, held) : [];
  if (!held || others.length === 0) return null;
  const axis: Axis = way === "left" || way === "right" ? "x" : "y";
  const forward = way === "right" || way === "down" ? 1 : -1;
  // where it stands among the others, whatever makes room
  const stand = (all: Place[], on: Axis) => middle(all.find((p) => p.name === name)!, on) - middle(around(all.filter((p) => p.name !== name)), on);
  const frame = around(desk);

  let best: Place[] | null = null;
  let least = Infinity;
  for (const to of others) {
    for (const side of SIDES) {
      const along = across(side.axis);
      for (const wanted of [held[along], to[along], middle(to, along) - size(held, along) / 2, end(to, along) - size(held, along)]) {
        for (const { desk: next, spot } of insert(others, held, to, side, wanted, frame)) {
          if (Math.abs(spot[along] - wanted) > 1) continue;
          const ahead = (stand(next, axis) - stand(desk, axis)) * forward;
          const aside = Math.abs(stand(next, across(axis)) - stand(desk, across(axis)));
          const cost = ahead + 3 * aside;
          if (ahead > 1 && cost < least) [best, least] = [next, cost];
        }
      }
    }
  }
  return best;
}

/** What the core is asked for: every lit screen's place, from the top-left corner. Null
 * when nothing moved. */
export function positions(before: Place[], after: Place[]): OutputChange[] | null {
  const now = home(before);
  const next = home(after);
  const moved = next.some((p) => now.some((o) => o.name === p.name && (o.x !== p.x || o.y !== p.y)));
  return moved ? next.map(({ name, x, y }) => ({ name, position: { x, y } })) : null;
}

/** Several wishes (places, main screen) in one: one change per screen, the last one wins. */
export function together(wishes: OutputChange[]): OutputChange[] {
  const main = wishes.findLast((c) => c.primary)?.name;
  return [...new Set(wishes.map((c) => c.name))]
    .map((name) => {
      const position = wishes.findLast((c) => c.name === name && c.position)?.position;
      return { name, ...(position && { position }), ...(name === main && { primary: true }) };
    })
    .filter((c) => Object.keys(c).length > 1);
}

/** The screens once these wishes are granted, before the core has answered. */
export function placed(outputs: Output[], wishes: OutputChange[]): Output[] {
  const changes = together(wishes);
  const main = changes.find((c) => c.primary)?.name;
  return outputs.map((o) => ({
    ...o,
    position: changes.find((c) => c.name === o.name)?.position ?? o.position,
    ...(main !== undefined && { primary: o.name === main, primaryByDefault: false }),
  }));
}

/** The screen next to `name`, and where `name` stands from it: said to screen readers. */
export function neighbour(desk: Place[], name: string): { name: string; way: Way } | null {
  const held = desk.find((p) => p.name === name);
  if (!held) return null;
  for (const to of desk) {
    const side = to === held ? undefined : stuck(held, to);
    if (side) return { name: to.name, way: side.axis === "x" ? (side.after ? "right" : "left") : side.after ? "down" : "up" };
  }
  return null;
}

/** The nearest screen on that side: arrows go there. */
export function toward(desk: Place[], name: string, way: Way): string | null {
  const from = desk.find((p) => p.name === name);
  if (!from) return null;
  const axis: Axis = way === "left" || way === "right" ? "x" : "y";
  const forward = way === "right" || way === "down" ? 1 : -1;
  const far = (p: Place) => {
    const ahead = (middle(p, axis) - middle(from, axis)) * forward;
    return ahead > 0 ? ahead + 2 * Math.abs(middle(p, across(axis)) - middle(from, across(axis))) : Infinity;
  };
  const [near] = desk.filter((p) => far(p) < Infinity).sort((a, b) => far(a) - far(b));
  return near?.name ?? null;
}
