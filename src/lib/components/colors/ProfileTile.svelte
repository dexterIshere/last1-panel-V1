<!-- A color profile as a picture of what it does, on its own game if it has one. A click puts it on the screen, the
     rest is in "…" or on a right click. -->
<script lang="ts">
  import type { ColorAdjust } from "$lib/api/types";
  import Preview from "$lib/components/colors/Preview.svelte";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Menu, { type MenuAction } from "$lib/components/ui/Menu.svelte";
  import { t } from "$lib/i18n.svelte";
  import { pictures } from "$lib/state/pictures.svelte";

  let {
    name,
    words = "",
    appId = null,
    adjust,
    vibrance,
    current,
    disabled = false,
    actions = [],
    onapply,
  }: {
    name: string;
    words?: string;
    /** Game whose picture is shown, the last one played otherwise. */
    appId?: number | null;
    adjust: ColorAdjust;
    vibrance: number;
    /** What the screen shows now. */
    current: boolean;
    disabled?: boolean;
    actions?: MenuAction[];
    onapply: () => void;
  } = $props();

  $effect(() => pictures.askScene(appId));

  let menu = $state<Menu | null>(null);
</script>

<li
  class="profile"
  oncontextmenu={(e) => {
    if (!menu) return;
    e.preventDefault();
    void menu.openAt(e.clientX, e.clientY);
  }}
>
  <button class="tile apply" data-tile aria-pressed={current} {disabled} onclick={onapply}>
    <span class="picture"><Preview {adjust} {vibrance} picture={pictures.scene(appId)} /></span>
    {#if current}<span class="here"><Icon name="coche" size={18} /><span class="sr-only">{t("Sur l'écran", "On screen")}</span></span>{/if}
    <span class="text" class:text--menu={actions.length > 0}>
      <strong>{name}</strong>
      <span>{words}</span>
    </span>
  </button>
  {#if actions.length > 0}
    <div class="more"><Menu bind:this={menu} label={t(`Autres actions : ${name}`, `More actions: ${name}`)} {actions} /></div>
  {/if}
</li>

<style>
  .profile {
    position: relative;
  }

  .apply {
    display: flex;
    flex-direction: column;
    width: 100%;
    height: 100%;
  }

  .picture {
    display: block;
    width: 100%;
    aspect-ratio: 2 / 1;
    overflow: hidden;
  }

  .here {
    position: absolute;
    top: 0;
    right: 0;
    display: grid;
    place-items: center;
    width: 2rem;
    height: 2rem;
    background: var(--color-volt);
    color: var(--color-on-volt);
  }

  .text {
    display: grid;
    align-content: center;
    width: 100%;
    min-height: 3.75rem;
    padding: var(--space-2) var(--space-4);
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .text--menu {
    padding-right: 3rem;
  }

  .text > * {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .text > :empty {
    display: none;
  }

  strong {
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
  }

  .more {
    position: absolute;
    right: 0.375rem;
    bottom: 0.625rem;
  }
</style>
