<!-- The screens where they stand on the desk, to scale. A click (or the arrows) picks
     one: it turns white. Dragged (or Shift and an arrow), it changes place: the others
     make room, and it sticks to them once let go. -->
<script lang="ts">
  import type { Output, OutputChange } from "$lib/api/types";
  import { num, t } from "$lib/i18n.svelte";
  import { drop, neighbour, placeable, places, positions, step, toward, type Place, type Way } from "$lib/screens";

  let {
    outputs,
    selected,
    movable = false,
    onpick,
    onmove,
  }: {
    outputs: Output[];
    selected: string;
    /** Screens can change place now. */
    movable?: boolean;
    onpick: (name: string) => void;
    onmove?: (changes: OutputChange[]) => void;
  } = $props();

  const id = $props.id();
  const WAYS: Record<string, Way> = { ArrowLeft: "left", ArrowRight: "right", ArrowUp: "up", ArrowDown: "down" };
  /** Pixels on the drawing: under it, a click; closer than that, edges line up. */
  const THRESHOLD = { mouse: 4, touch: 9 };
  const MAGNET = 12;

  interface Held {
    name: string;
    /** The drawing when it was taken: it keeps that size until the end. */
    plan: ReturnType<typeof places>;
    /** Pixels of the drawing for one of the desktop. */
    scale: number;
    /** Where the pointer brings it, and where it's drawn: never outside the page. */
    at: { x: number; y: number };
    drawn: { x: number; y: number };
  }

  let stage: HTMLElement;
  let press: { id: number; name: string; x: number; y: number; reach: number; box: DOMRect; page: DOMRect } | null = null;
  let held = $state.raw<Held | null>(null);
  /** The click that ends a drag picks nothing. */
  let dragged = false;
  let said = $state("");

  const several = $derived(outputs.filter(placeable).length > 1);
  const free = $derived(movable && several);
  const plan = $derived(places(outputs));
  const view = $derived(held?.plan ?? plan);
  const lit = $derived(view.screens.filter((p) => outputs.some((o) => o.name === p.name && placeable(o))));
  const desk = $derived(held ? drop(lit, held.name, held.at, MAGNET / held.scale) : lit);
  const slot = $derived(held && desk.find((p) => p.name === held!.name));
  const right = (all: Place[]) => Math.max(0, ...all.map((p) => p.x + p.width));

  /** Where a screen is drawn: under the pointer, in its place, or without one, on the right
   * of the others. */
  function spot(place: Place): { x: number; y: number } {
    if (held?.name === place.name) return held.drawn;
    return desk.find((p) => p.name === place.name) ?? { x: place.x + right(desk) - right(lit), y: place.y };
  }

  const vars = (p: { x: number; y: number }, size: { width: number; height: number }) =>
    `--x:${p.x - view.width / 2};--y:${p.y - view.height / 2};--w:${size.width};--h:${size.height}`;
  const label = (name: string) => outputs.find((o) => o.name === name)?.label ?? name;

  function down(e: PointerEvent & { currentTarget: HTMLElement }, output: Output) {
    dragged = false;
    if (!free || !placeable(output) || e.button !== 0 || !e.isPrimary) return;
    const page = (stage.closest("main") ?? document.documentElement).getBoundingClientRect();
    press = { id: e.pointerId, name: output.name, x: e.clientX, y: e.clientY, reach: e.pointerType === "mouse" ? THRESHOLD.mouse : THRESHOLD.touch, box: e.currentTarget.getBoundingClientRect(), page };
    e.currentTarget.setPointerCapture(e.pointerId);
  }

  function move(e: PointerEvent) {
    if (!press || e.pointerId !== press.id) return;
    const { name, box, page } = press;
    const [x, y] = [e.clientX - press.x, e.clientY - press.y];
    if (!held && Math.hypot(x, y) < press.reach) return;
    dragged = true;
    const taken = held?.plan ?? plan;
    const from = taken.screens.find((p) => p.name === name);
    if (!from) return stop();
    const scale = held?.scale ?? Math.min(stage.clientWidth / plan.width, stage.clientHeight / plan.height);
    const inside = (by: number, low: number, high: number) => Math.min(Math.max(0, high), Math.max(Math.min(0, low), by));
    held = {
      name,
      plan: taken,
      scale,
      at: { x: from.x + x / scale, y: from.y + y / scale },
      drawn: { x: from.x + inside(x, page.left - box.left, page.right - box.right) / scale, y: from.y + inside(y, page.top - box.top, page.bottom - box.bottom) / scale },
    };
  }

  function up(e: PointerEvent) {
    if (e.pointerId !== press?.id) return;
    const [name, from, to] = [held?.name, lit, desk];
    stop();
    if (name && free) put(name, from, to);
  }

  /** Back to where it was. */
  function stop() {
    press = null;
    held = null;
  }

  function put(name: string, from: Place[], to: Place[]) {
    const changes = positions(from, to);
    if (!changes) return;
    onmove?.(changes);
    const near = neighbour(to, name);
    if (!near) return;
    const a = label(name);
    const b = label(near.name) === a ? t("l'autre", "the other one") : label(near.name);
    said = {
      left: t(`${a} est à gauche de ${b}`, `${a} is on the left of ${b}`),
      right: t(`${a} est à droite de ${b}`, `${a} is on the right of ${b}`),
      up: t(`${a} est au-dessus de ${b}`, `${a} is above ${b}`),
      down: t(`${a} est en dessous de ${b}`, `${a} is below ${b}`),
    }[near.way];
  }

  function key(e: KeyboardEvent, output: Output) {
    const way = WAYS[e.key];
    if (!way || e.ctrlKey || e.altKey || e.metaKey) return;
    e.preventDefault();
    if (held) return;
    if (e.shiftKey) {
      const next = free && placeable(output) ? step(lit, output.name, way) : null;
      if (next) put(output.name, lit, next);
      return;
    }
    const to = toward(plan.screens, output.name, way);
    if (!to) return;
    onpick(to);
    focus(to);
  }

  function escape(e: KeyboardEvent) {
    if (e.key !== "Escape" || !held) return;
    e.preventDefault();
    e.stopPropagation();
    stop();
  }

  // the page scrolling under a screen being moved would take it away from the pointer
  const moving = $derived(held !== null);
  $effect(() => {
    if (!moving) return;
    const still = (e: WheelEvent) => e.preventDefault();
    window.addEventListener("wheel", still, { passive: false, capture: true });
    return () => window.removeEventListener("wheel", still, { capture: true });
  });

  /** The keyboard goes back to the picked screen. */
  export function focus(name = selected) {
    [...stage.querySelectorAll<HTMLElement>("[role=radio]")].find((el) => el.dataset.screen === name)?.focus();
  }

  const mode = (o: Output) =>
    !o.enabled
      ? [t("Éteint", "Off")]
      : o.mirrorOf !== null
        ? [t(`Même image que ${label(o.mirrorOf)}`, `Same picture as ${label(o.mirrorOf)}`)]
        : o.currentMode
          ? [`${o.currentMode.width} × ${o.currentMode.height}`, `${num(Math.round(o.currentMode.refreshMhz / 1000))} Hz`]
          : [];
</script>

<svelte:window onkeydowncapture={escape} onblur={stop} />

<div class="map">
  <div class="stage" class:moving bind:this={stage} role="radiogroup" aria-label={t("Écrans", "Screens")} style:--width={view.width} style:--height={view.height}>
    {#if held && slot}<span class="slot" style={vars(slot, slot)}></span>{/if}
    {#each view.screens as place (place.name)}
      {@const output = outputs.find((o) => o.name === place.name)}
      {#if output}
        {@const on = place.name === selected}
        <button
          role="radio"
          aria-checked={on}
          aria-describedby={free && placeable(output) ? `${id}-keys` : undefined}
          aria-keyshortcuts={free && placeable(output) ? "Shift+ArrowLeft Shift+ArrowRight Shift+ArrowUp Shift+ArrowDown" : undefined}
          tabindex={on ? 0 : -1}
          data-screen={place.name}
          class:off={!placeable(output)}
          class:free={free && placeable(output)}
          class:held={held?.name === place.name}
          style={vars(spot(place), place)}
          onpointerdown={(e) => down(e, output)}
          onpointermove={move}
          onpointerup={up}
          onpointercancel={stop}
          onlostpointercapture={stop}
          oncontextmenu={(e) => {
            // a finger that stays down is about to drag
            if (press) e.preventDefault();
          }}
          onkeydown={(e) => key(e, output)}
          onclick={(e) => {
            // 0: Enter or Space
            if (!dragged || e.detail === 0) onpick(place.name);
            dragged = false;
          }}
        >
          <span class="screen"><span class="glass">
            <svg class="light" viewBox="0 0 160 90" preserveAspectRatio="none" aria-hidden="true"><path d="M96 0h40l-90 90h-40zM150 0h10v8l-82 82h-18z" /></svg>
            <strong>{output.label}</strong>
            <span class="words">{#each mode(output) as part, i (i)}{#if i > 0}<span class="dot">{" · "}</span>{/if}<span class="part">{part}</span>{/each}</span>
            {#if output.primary && !output.primaryByDefault && several}<span class="main">{t("Principal", "Main")}</span>{/if}
          </span></span>
        </button>
      {/if}
    {/each}
  </div>
  {#if free}
    <p class="help">{t("Glissez les écrans pour les ranger comme sur votre bureau.", "Drag the screens to match your desk.")}</p>
    <span class="sr-only" id="{id}-keys">{t("Maj et une flèche le déplacent.", "Shift and an arrow move it.")}</span>
  {/if}
  <p class="sr-only" role="status">{said}</p>
</div>

<style>
  .map {
    display: grid;
    gap: var(--space-4);
    padding: var(--space-2) 0;
  }

  /* as big as the height allows, never wider than the page. Its own size never depends on
     where the screens are: nothing jumps under the pointer, nor under the drawing */
  .stage {
    --scale: min(100cqw / var(--width), 100cqh / var(--height));
    position: relative;
    container-type: size;
    contain: layout;
    height: clamp(11rem, 32vh, 19rem);
  }

  /* a screen being moved goes over the page, not under the next tile */
  .moving {
    z-index: 3;
  }

  button,
  .slot {
    position: absolute;
    top: 50%;
    left: 50%;
    width: calc(var(--w) * var(--scale));
    height: calc(var(--h) * var(--scale));
    translate: calc(var(--x) * var(--scale)) calc(var(--y) * var(--scale));
    transition:
      translate var(--duration-move) var(--ease-out),
      width var(--duration-move) var(--ease-out),
      height var(--duration-move) var(--ease-out);
  }

  button {
    padding: 3px;
    border: 0;
    background: transparent;
    cursor: pointer;
  }

  .free {
    cursor: grab;
    touch-action: none;
  }

  .held {
    z-index: 1;
    cursor: grabbing;
    transition: none;
  }

  /* where it lands */
  .slot {
    padding: 3px;
  }

  .slot::before {
    content: "";
    display: block;
    height: 100%;
    background: var(--color-panel-soft);
    clip-path: var(--shape-cut);
  }

  /* a frame, its glass and the light on it: the shape of the "ecran" icon */
  .screen {
    display: block;
    width: 100%;
    height: 100%;
    padding: 0.5rem;
    background: var(--color-border);
    clip-path: var(--shape-cut);
    transition: background var(--duration-fast) var(--ease-out);
  }

  .glass {
    --cut: 0.625rem;
    position: relative;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    width: 100%;
    height: 100%;
    padding: var(--space-1);
    overflow: hidden;
    container-type: size;
    background: var(--color-surface);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    text-align: center;
    clip-path: var(--shape-cut);
  }

  .light {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    fill: var(--color-surface-raised);
  }

  strong,
  .words {
    position: relative;
    max-width: 100%;
  }

  strong {
    overflow: hidden;
    color: var(--color-text);
    font-size: var(--text-lg);
    line-height: 1.3;
    text-overflow: ellipsis;
  }

  .part {
    display: inline-block;
    white-space: nowrap;
  }

  /* on its side: one under the other */
  @container (max-width: 9rem) and (min-height: 6rem) {
    .part {
      display: block;
    }

    .dot {
      display: none;
    }
  }

  /* tiny ones, when there are many or one above the other: the name first */
  @container (max-width: 6rem) or (max-height: 5rem) {
    strong {
      font-size: var(--text-sm);
    }

    .words {
      font-size: var(--text-2xs);
    }
  }

  @container (max-width: 5rem) or (max-height: 3rem) {
    strong {
      font-size: var(--text-2xs);
    }

    .words {
      display: none;
    }
  }

  button:hover .screen {
    background: var(--color-border-strong);
  }

  .off .light {
    display: none;
  }

  /* lifted */
  .held .screen,
  .held:hover .screen {
    background: var(--color-border-input);
  }

  [aria-checked="true"] .screen,
  [aria-checked="true"]:hover .screen {
    background: var(--color-heading);
  }

  [aria-checked="true"] strong {
    color: var(--color-heading);
  }

  [aria-checked="true"] .words {
    color: var(--color-text);
  }

  /* the main screen: a tag in the panel's teal, stuck in the corner, cut like the rest */
  .main {
    position: absolute;
    top: 0;
    right: 0;
    padding: 0.125rem var(--space-2) 0.1875rem 0.875rem;
    background: var(--color-panel);
    color: var(--color-on-volt);
    font: 700 var(--text-xs) / 1.4 var(--font-body);
    clip-path: polygon(0 0, 100% 0, 100% 100%, 0.625rem 100%, 0 calc(100% - 0.625rem));
  }

  /* no height to spare: the name goes under the tag */
  @container (max-height: 5rem) {
    .glass:has(.main) strong {
      margin-top: 1rem;
    }
  }

  @container (max-width: 5rem) {
    .main {
      left: 0;
      padding: 0.125rem 0;
      font-size: var(--text-2xs);
      letter-spacing: -0.03em;
      clip-path: none;
    }
  }

  .help {
    color: var(--color-text-muted);
    font-size: var(--text-sm);
    text-align: center;
  }
</style>
