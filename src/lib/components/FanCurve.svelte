<!-- Fan curve: points to drag, temperature across and speed up. The same points as
     numbers underneath, for the keyboard and for exact values. -->
<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import type { FanLimits } from "$lib/api/types";
  import { coldest, movePoint, tidyCurve, type FanPoint } from "$lib/gpu";
  import { percent, t } from "$lib/i18n.svelte";

  let { points = $bindable(), limits, current }: { points: FanPoint[]; limits: FanLimits; current?: number | null } = $props();

  const W = 640;
  const H = 200;
  const MIN = 20;
  const x = (temp: number) => ((temp - MIN) / (100 - MIN)) * W;
  const y = (speed: number) => H - (speed / 100) * H;
  const path = $derived(points.map(([temp, speed], i) => `${i ? "L" : "M"}${x(temp).toFixed(1)} ${y(speed).toFixed(1)}`).join(""));
  /** The card wants this many points, no more, no less: none to add or remove. */
  const set = $derived(limits.minPoints === limits.maxPoints);
  let held = $state<number | null>(null);

  /** The nearest point follows the pointer until it's let go. */
  function drag(svg: SVGSVGElement) {
    const at = (e: PointerEvent) => {
      const point = new DOMPoint(e.clientX, e.clientY).matrixTransform(svg.getScreenCTM()!.inverse());
      return { x: point.x, y: point.y };
    };
    const down = (e: PointerEvent) => {
      const p = at(e);
      const far = points.map(([a, b]) => Math.hypot(x(a) - p.x, y(b) - p.y));
      const nearest = far.indexOf(Math.min(...far));
      if (far[nearest] > 40) return;
      held = nearest;
      svg.setPointerCapture(e.pointerId);
      move(e);
    };
    const move = (e: PointerEvent) => {
      if (held === null) return;
      const p = at(e);
      points = movePoint(points, held, MIN + (p.x / W) * (100 - MIN), ((H - p.y) / H) * 100, limits);
    };
    const up = () => (held = null);
    svg.addEventListener("pointerdown", down);
    svg.addEventListener("pointermove", move);
    svg.addEventListener("pointerup", up);
    svg.addEventListener("pointercancel", up);
    return {
      destroy() {
        svg.removeEventListener("pointerdown", down);
        svg.removeEventListener("pointermove", move);
        svg.removeEventListener("pointerup", up);
        svg.removeEventListener("pointercancel", up);
      },
    };
  }

  const tidy = () => (points = tidyCurve(points, limits));

  function add() {
    const last = points.at(-1) ?? [60, 50];
    // a full curve grows in its widest gap
    if (last[0] >= limits.maxTemperature) {
      const gaps = points.slice(1).map((p, i) => p[0] - points[i][0]);
      const i = gaps.indexOf(Math.max(...gaps));
      const [a, b] = [points[i], points[i + 1]];
      points = [...points.slice(0, i + 1), [Math.round((a[0] + b[0]) / 2), Math.round((a[1] + b[1]) / 2)], ...points.slice(i + 1)];
    } else points = [...points, [Math.min(limits.maxTemperature, last[0] + 5), Math.min(100, last[1] + 10)]];
  }
</script>

<div class="curve">
  <svg viewBox="-54 -14 {W + 82} {H + 42}" class:held={held !== null} role="img" aria-label={t("Courbe des ventilateurs", "Fan curve")} use:drag>
    <!-- the lowest speed the card takes: points stop there -->
    {#each [0, limits.minPercent, 60, 100] as speed (speed)}
      <path class="grid" d="M0 {y(speed)}H{W}" />
      <text x="-10" y={y(speed) + 4} text-anchor="end">{percent(speed)}</text>
    {/each}
    {#each [20, 40, 60, 80, 100] as temp (temp)}
      <text x={x(temp)} y={H + 24} text-anchor="middle">{temp} °C</text>
    {/each}
    <path class="under" d="{path}V{H}H{x(points[0]?.[0] ?? MIN)}Z" />
    {#if current != null}<path class="now" d="M{x(Math.min(100, Math.max(MIN, current)))} 0V{H}" />{/if}
    <path class="line" d={path} />
    {#each points as [temp, speed], index (index)}
      <rect class:on={held === index} x={x(temp) - 8} y={y(speed) - 8} width="16" height="16" />
    {/each}
  </svg>
  <div class="points">
    {#each points as point, index (index)}
      <div class="point">
        <label><input type="number" min={coldest(limits)} max={limits.maxTemperature} bind:value={point[0]} onchange={tidy} aria-label={t(`Point ${index + 1}, température`, `Point ${index + 1}, temperature`)} />°C</label>
        <label><input type="number" min={limits.minPercent} max="100" bind:value={point[1]} onchange={tidy} aria-label={t(`Point ${index + 1}, vitesse`, `Point ${index + 1}, speed`)} />%</label>
        {#if !set}<button class="icon-btn" aria-label={t(`Retirer le point ${index + 1}`, `Remove point ${index + 1}`)} disabled={points.length <= limits.minPoints} onclick={() => (points = points.filter((_, i) => i !== index))}>
          <Icon name="croix" size={18} />
        </button>{/if}
      </div>
    {/each}
    {#if !set}<button class="btn" onclick={add} disabled={points.length >= limits.maxPoints}><Icon name="plus" size={18} />{t("Ajouter un point", "Add a point")}</button>{/if}
  </div>
</div>

<style>
  .curve {
    display: grid;
    gap: var(--space-4);
  }

  svg {
    display: block;
    width: 100%;
    cursor: grab;
    touch-action: none;
  }

  svg.held {
    cursor: grabbing;
  }

  text {
    fill: var(--color-text-muted);
    font-size: 13px;
  }

  .grid {
    stroke: var(--color-border);
  }

  .now {
    stroke: var(--color-warning);
    stroke-width: 2;
    stroke-dasharray: 4 4;
  }

  .under {
    fill: var(--color-surface-raised);
  }

  .line {
    fill: none;
    stroke: var(--color-heading);
    stroke-width: 3;
  }

  rect {
    fill: var(--color-heading);
    stroke: var(--color-surface);
    stroke-width: 3;
  }

  rect.on {
    fill: var(--color-volt);
  }

  .points {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(15rem, 1fr));
    align-items: center;
    gap: var(--space-2) var(--space-4);
  }

  .point {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .point label {
    display: flex;
    align-items: center;
    gap: var(--space-1);
    color: var(--color-text-muted);
  }

  .point input {
    width: 4.25rem;
  }
</style>
