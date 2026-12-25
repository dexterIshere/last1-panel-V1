<!-- A list to pick from, when there are too many choices for buttons. Not a <select>:
     WebKitGTK hands it over to the desktop, gray box and white list whatever the page says.
     Same keys: arrows, Home, End, the first letters, Enter, Escape. -->
<script lang="ts" generics="T extends string | number | null">
  import Icon from "$lib/components/ui/Icon.svelte";
  import { spell } from "$lib/util/spell";
  import { tick } from "svelte";

  let {
    label,
    options,
    value,
    placeholder = "",
    picked = false,
    disabled = false,
    onchoose,
  }: {
    label: string;
    options: { value: T; label: string }[];
    value: T;
    /** Shown when the value isn't one of the options. */
    placeholder?: string;
    /** The choice in use is in this list, next to buttons that aren't: white, like them. */
    picked?: boolean;
    disabled?: boolean;
    onchoose: (value: T) => void;
  } = $props();

  const id = $props.id();
  const current = $derived(options.findIndex((option) => option.value === value));
  let trigger: HTMLButtonElement;
  let list = $state<HTMLElement | null>(null);
  let at = $state<{ left: number; width: number; top?: number; bottom?: number; height: number } | null>(null);
  const items = () => [...(list?.querySelectorAll<HTMLElement>("button") ?? [])];
  const typed = spell();

  async function open() {
    const box = trigger.getBoundingClientRect();
    const below = window.innerHeight - box.bottom - 12;
    const above = box.top - 12;
    // under the box, over it when there's more room there
    const down = below >= Math.min(320, options.length * 40 + 14) || below >= above;
    at = {
      left: box.left,
      width: box.width,
      height: Math.min(320, down ? below : above),
      ...(down ? { top: box.bottom + 4 } : { bottom: window.innerHeight - box.top + 4 }),
    };
    await tick();
    const item = items()[Math.max(0, current)];
    item?.scrollIntoView({ block: "center" });
    item?.focus({ preventScroll: true });
  }

  function close() {
    at = null;
    trigger.focus();
  }

  function keydown(event: KeyboardEvent) {
    const all = items();
    const now = all.indexOf(document.activeElement as HTMLElement);
    let to = -1;
    if (event.key === "Escape" || event.key === "Tab") close();
    else if (event.key === "ArrowDown") to = Math.min(all.length - 1, now + 1);
    else if (event.key === "ArrowUp") to = Math.max(0, now - 1);
    else if (event.key === "Home") to = 0;
    else if (event.key === "End") to = all.length - 1;
    else if (event.key.length === 1 && event.key !== " " && !event.ctrlKey && !event.altKey && !event.metaKey)
      to = typed(event.key, options.map((option) => option.label), now);
    else return;
    event.preventDefault();
    event.stopPropagation();
    all[to]?.focus();
  }
</script>

<svelte:window
  onpointerdown={(e) => {
    if (at && e.target instanceof Node && !list?.contains(e.target) && !trigger.contains(e.target)) at = null;
  }}
  onscrollcapture={(e) => {
    if (e.target !== list) at = null;
  }}
  onresize={() => (at = null)}
  onblur={() => (at = null)}
/>

<button
  bind:this={trigger}
  class="box"
  class:box--picked={picked}
  type="button"
  role="combobox"
  aria-label={label}
  aria-haspopup="listbox"
  aria-expanded={at !== null}
  aria-controls="{id}-list"
  {disabled}
  onclick={() => (at ? close() : void open())}
  onkeydown={(e) => {
    if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
    e.preventDefault();
    e.stopPropagation();
    void open();
  }}
>
  <span>{options[current]?.label ?? placeholder}</span>
  <Icon name="chevron" size={18} turned />
</button>

{#if at}
  <div
    bind:this={list}
    id="{id}-list"
    class="list"
    role="listbox"
    aria-label={label}
    tabindex="-1"
    style:left="{at.left}px"
    style:top={at.top === undefined ? "auto" : `${at.top}px`}
    style:bottom={at.bottom === undefined ? "auto" : `${at.bottom}px`}
    style:min-width="{at.width}px"
    style:max-height="{at.height}px"
    onkeydown={keydown}
  >
    {#each options as option, i (option.value)}
      <button
        class="item"
        type="button"
        role="option"
        aria-selected={i === current}
        onclick={() => {
          close();
          if (i !== current) onchoose(option.value);
        }}
      >
        {option.label}{#if i === current}<Icon name="coche" size={16} />{/if}
      </button>
    {/each}
  </div>
{/if}

<style>
  .box {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    min-width: var(--list-width, 11rem);
    min-height: 2.5rem;
    padding: 0 0.625rem 0 var(--space-3);
    border: 1px solid var(--color-border-input);
    border-radius: var(--radius-md);
    background: var(--color-surface-raised);
    color: var(--color-heading);
    font-weight: 500;
    text-align: left;
    cursor: pointer;
  }

  .box > span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .box:hover:not(:disabled) {
    background: var(--color-surface-hover);
  }

  .box--picked,
  .box--picked:hover:not(:disabled) {
    border-color: transparent;
    background: var(--color-heading);
    color: var(--color-bg);
    font-weight: 600;
  }

  .box:disabled {
    cursor: not-allowed;
    opacity: 0.5;
  }

  .list {
    position: fixed;
    z-index: 5;
    padding: 6px;
    overflow-y: auto;
    border: var(--border);
    background: var(--color-surface-raised);
    animation: appear var(--duration-fast) var(--ease-out);
  }

  .item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    width: 100%;
    min-height: 2.5rem;
    padding: 0 0.625rem;
    border: 0;
    background: transparent;
    color: var(--color-heading);
    font-weight: 400;
    text-align: left;
    cursor: pointer;
  }

  .item[aria-selected="true"] {
    font-weight: 600;
  }

  .item:hover,
  .item:focus-visible {
    background: var(--color-border);
  }

  .item:focus-visible {
    box-shadow: none;
    outline: 2px solid var(--color-focus);
    outline-offset: -2px;
  }

  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
