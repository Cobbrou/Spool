<script module lang="ts">
  import type Star from '@lucide/svelte/icons/star';

  export type MenuEntry = {
    label: string;
    icon?: typeof Star;
    danger?: boolean;
    /// Return `true` to keep the menu open (a delete asking to be confirmed).
    run: () => boolean | void;
  };
</script>

<script lang="ts">
  // A card's right-click menu (LIB-13), in the WAI-ARIA menu pattern: focus
  // moves into it, arrows, Home/End and type-ahead pick an entry, Enter or
  // Space runs it, Escape or Tab or a click outside closes it. The caller puts
  // the focus back on what opened it.
  import { onMount, tick } from 'svelte';
  import { cn } from '../lib/cn';
  import { typeahead } from '../lib/typeahead';

  let {
    x,
    y,
    entries,
    ariaLabel,
    onClose,
  }: {
    x: number;
    y: number;
    entries: MenuEntry[];
    ariaLabel: string;
    onClose: () => void;
  } = $props();

  let menu = $state<HTMLUListElement>();
  let active = $state(0);
  let top = $state(0);
  let left = $state(0);
  let query = '';
  let queryTimer: ReturnType<typeof setTimeout> | undefined;

  onMount(async () => {
    await tick();
    if (!menu) return;
    // Inside the window, flipped up or left when it would overflow.
    top = y + menu.offsetHeight > innerHeight - 8 ? Math.max(8, y - menu.offsetHeight) : y;
    left = x + menu.offsetWidth > innerWidth - 8 ? Math.max(8, x - menu.offsetWidth) : x;
    focus(0);
  });

  function focus(index: number) {
    active = Math.max(0, Math.min(entries.length - 1, index));
    menu?.querySelectorAll<HTMLElement>('[role="menuitem"]')[active]?.focus();
  }

  function run(index: number) {
    if (!entries[index]?.run()) onClose();
    else void tick().then(() => focus(index));
  }

  function onKeydown(e: KeyboardEvent) {
    switch (e.key) {
      case 'ArrowDown':
        focus(active === entries.length - 1 ? 0 : active + 1);
        break;
      case 'ArrowUp':
        focus(active === 0 ? entries.length - 1 : active - 1);
        break;
      case 'Home':
        focus(0);
        break;
      case 'End':
        focus(entries.length - 1);
        break;
      case 'Enter':
      case ' ':
        run(active);
        break;
      case 'Escape':
      case 'Tab':
        onClose();
        break;
      default: {
        if (e.key.length !== 1 || e.ctrlKey || e.altKey || e.metaKey) return;
        clearTimeout(queryTimer);
        query += e.key;
        queryTimer = setTimeout(() => (query = ''), 500);
        const found = typeahead(
          entries.map((entry) => entry.label),
          query,
          active,
        );
        if (found >= 0) focus(found);
      }
    }
    e.preventDefault();
    e.stopPropagation();
  }

  function onWindowPointerDown(e: PointerEvent) {
    if (!menu?.contains(e.target as Node)) onClose();
  }
</script>

<svelte:window onpointerdown={onWindowPointerDown} onblur={onClose} onresize={onClose} />

<!-- svelte-ignore a11y_no_noninteractive_element_interactions: the menu pattern handles keys on the menu -->
<ul
  bind:this={menu}
  class="animate-popover fixed z-50 m-0 min-w-44 max-w-xs origin-top-left list-none rounded-lg border border-strong bg-elevated p-1 shadow-popover"
  role="menu"
  aria-label={ariaLabel}
  tabindex="-1"
  style:top={`${top}px`}
  style:left={`${left}px`}
  onkeydown={onKeydown}
  oncontextmenu={(e) => e.preventDefault()}
>
  {#each entries as entry, i (i)}
    <li role="none">
      <button
        type="button"
        role="menuitem"
        tabindex={i === active ? 0 : -1}
        class={cn(
          'flex w-full cursor-pointer items-center gap-2 whitespace-nowrap rounded-sm px-2 py-1.5 text-left text-sm select-none transition-colors duration-100 focus:bg-elevated-hover focus:outline-none',
          entry.danger ? 'text-danger hover:bg-danger-soft' : 'text-foreground hover:bg-elevated-hover',
        )}
        onpointerenter={() => focus(i)}
        onclick={() => run(i)}
      >
        {#if entry.icon}
          <entry.icon size={14} class={entry.danger ? 'shrink-0 text-danger' : 'shrink-0 text-secondary'} aria-hidden="true" />
        {/if}
        <span>{entry.label}</span>
      </button>
    </li>
  {/each}
</ul>
