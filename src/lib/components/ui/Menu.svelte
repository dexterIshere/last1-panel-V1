<!-- "…" menu: the rare actions of a tile. Also opened by a right click or the Menu
     key on the tile (`openAt`), never only that way. -->
<script lang="ts" module>
  import type { IconName } from "$lib/icons";

  export interface MenuAction {
    label: string;
    icon: IconName;
    danger?: boolean;
    disabled?: boolean;
    run: () => void;
  }
</script>

<script lang="ts">
  import Icon from "$lib/components/ui/Icon.svelte";
  import { tick } from "svelte";

  let { label, actions }: { label: string; actions: MenuAction[] } = $props();

  const WIDTH = 256;
  let trigger: HTMLButtonElement;
  let list = $state<HTMLElement | null>(null);
  let at = $state<{ x: number; y: number } | null>(null);
  let before: Element | null = null;

  export async function openAt(x: number, y: number) {
    before = document.activeElement;
    at = { x: Math.max(8, Math.min(x, window.innerWidth - WIDTH - 8)), y };
    await tick();
    if (!list || !at) return;
    at.y = Math.max(8, Math.min(y, window.innerHeight - list.offsetHeight - 8));
    list.querySelector<HTMLElement>("button")?.focus({ focusVisible: false } as FocusOptions);
  }

  function toggle() {
    if (at) return close();
    const box = trigger.getBoundingClientRect();
    void openAt(box.right - WIDTH, box.bottom + 4);
  }

  function close() {
    at = null;
    if (before instanceof HTMLElement && before.isConnected) before.focus();
  }

  function keydown(event: KeyboardEvent) {
    const items = [...(list?.querySelectorAll<HTMLElement>("button:not(:disabled)") ?? [])];
    const now = items.indexOf(document.activeElement as HTMLElement);
    if (event.key === "Escape" || event.key === "Tab") close();
    else if (event.key === "ArrowDown") items[(now + 1) % items.length]?.focus();
    else if (event.key === "ArrowUp") items[(now - 1 + items.length) % items.length]?.focus();
    else if (event.key === "Home") items[0]?.focus();
    else if (event.key === "End") items[items.length - 1]?.focus();
    else return;
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<svelte:window
  onpointerdown={(e) => {
    if (at && e.target instanceof Node && !list?.contains(e.target) && !trigger.contains(e.target)) at = null;
  }}
  onblur={() => (at = null)}
/>

<button bind:this={trigger} class="icon-btn" aria-label={label} aria-haspopup="menu" aria-expanded={at !== null} onclick={toggle}>
  <Icon name="menu" size={20} />
</button>

{#if at}
  <div bind:this={list} class="menu" role="menu" aria-label={label} tabindex="-1" style:left="{at.x}px" style:top="{at.y}px" style:width="{WIDTH}px" onkeydown={keydown}>
    {#each actions as action (action.label)}
      <button
        class="menu__item"
        class:menu__item--danger={action.danger}
        role="menuitem"
        disabled={action.disabled}
        onclick={() => {
          close();
          action.run();
        }}
      >
        <Icon name={action.icon} size={18} />{action.label}
      </button>
    {/each}
  </div>
{/if}

<style>
  .menu {
    position: fixed;
    z-index: 5;
    padding: 6px;
    border: var(--border);
    background: var(--color-surface-raised);
    animation: appear var(--duration-fast) var(--ease-out);
  }

  .menu__item {
    display: flex;
    align-items: center;
    gap: 0.625rem;
    width: 100%;
    min-height: 2.5rem;
    padding: 0 0.625rem;
    border: 0;
    background: transparent;
    color: var(--color-heading);
    text-align: left;
    cursor: pointer;
  }

  .menu__item:hover:not(:disabled),
  .menu__item:focus-visible {
    background: var(--color-border);
  }

  .menu__item:focus-visible {
    box-shadow: none;
    outline: 2px solid var(--color-focus);
    outline-offset: -2px;
  }

  .menu__item--danger {
    color: var(--color-danger);
  }

  .menu__item:disabled {
    cursor: not-allowed;
    opacity: 0.45;
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
