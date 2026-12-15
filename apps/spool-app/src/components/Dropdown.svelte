<script lang="ts" generics="T extends string | number">
  // The app's select (UX-13, UX-17): a select-only combobox in the WAI-ARIA
  // pattern. Focus stays on the trigger, the active option is announced through
  // aria-activedescendant: arrows, Home/End, Page Up/Down, Enter or Space to
  // choose, Escape to close, type-ahead. Closes on an outside click.
  import Check from '@lucide/svelte/icons/check';
  import ChevronDown from '@lucide/svelte/icons/chevron-down';
  import { tick } from 'svelte';
  import { typeahead } from '../lib/typeahead';

  type Option = { value: T; label: string };

  let {
    value = $bindable(),
    options,
    onchange,
    id,
    ariaLabel,
    disabled = false,
    mono = false,
  }: {
    value: T;
    options: Option[];
    onchange?: (value: T) => void;
    /// For a `<label for>`; without one, give `ariaLabel`.
    id?: string;
    ariaLabel?: string;
    disabled?: boolean;
    /// Technical values (resolutions, bitrates…) in the monospace font.
    mono?: boolean;
  } = $props();

  const uid = $props.id();
  let open = $state(false);
  let active = $state(-1);
  let top = $state(0);
  let left = $state(0);
  let minWidth = $state(0);
  let trigger = $state<HTMLButtonElement>();
  let list = $state<HTMLUListElement>();
  let query = '';
  let queryTimer: ReturnType<typeof setTimeout> | undefined;

  const selectedIndex = $derived(options.findIndex((o) => o.value === value));
  const selectedLabel = $derived(options[selectedIndex]?.label ?? '');

  async function show(index: number) {
    if (disabled || options.length === 0 || !trigger) return;
    active = Math.max(0, Math.min(options.length - 1, index));
    minWidth = trigger.getBoundingClientRect().width;
    open = true;
    await tick();
    place();
  }

  // Fixed, so no scrolling or clipping parent cuts it; above the trigger when
  // there is no room below.
  function place() {
    if (!trigger || !list) return;
    const r = trigger.getBoundingClientRect();
    const h = list.offsetHeight;
    const fitsBelow = r.bottom + 4 + h <= innerHeight - 8 || r.top - 4 - h < 8;
    top = fitsBelow ? r.bottom + 4 : r.top - 4 - h;
    left = Math.max(8, Math.min(r.left, innerWidth - list.offsetWidth - 8));
  }

  function close() {
    open = false;
    query = '';
  }

  function choose(index: number) {
    const option = options[index];
    close();
    if (option && option.value !== value) {
      value = option.value;
      onchange?.(option.value);
    }
  }

  function search(key: string): number {
    clearTimeout(queryTimer);
    query += key;
    queryTimer = setTimeout(() => (query = ''), 500);
    return typeahead(
      options.map((o) => o.label),
      query,
      open ? active : selectedIndex,
    );
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.altKey || e.ctrlKey || e.metaKey) return;
    const last = options.length - 1;
    const printable = e.key.length === 1 && e.key !== ' ';
    if (!open) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp' || e.key === 'Enter' || e.key === ' ') {
        void show(selectedIndex);
      } else if (e.key === 'Home') {
        void show(0);
      } else if (e.key === 'End') {
        void show(last);
      } else if (printable) {
        const found = search(e.key);
        void show(found >= 0 ? found : selectedIndex);
      } else {
        return;
      }
    } else {
      switch (e.key) {
        case 'ArrowDown':
          active = Math.min(last, active + 1);
          break;
        case 'ArrowUp':
          active = Math.max(0, active - 1);
          break;
        case 'Home':
          active = 0;
          break;
        case 'End':
          active = last;
          break;
        case 'PageDown':
          active = Math.min(last, active + 10);
          break;
        case 'PageUp':
          active = Math.max(0, active - 10);
          break;
        case 'Enter':
        case ' ':
          choose(active);
          break;
        case 'Escape':
          close();
          break;
        case 'Tab':
          close();
          return;
        default: {
          if (!printable) return;
          const found = search(e.key);
          if (found >= 0) active = found;
        }
      }
    }
    // Handled here: not by the button's own click, nor by the page shortcuts.
    e.preventDefault();
    e.stopPropagation();
  }

  $effect(() => {
    if (open && list && active >= 0) list.children[active]?.scrollIntoView({ block: 'nearest' });
  });

  $effect(() => {
    if (!open) return;
    const onScroll = (e: Event) => {
      if (e.target !== list) close();
    };
    const onPointer = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (target && !trigger?.contains(target) && !list?.contains(target)) close();
    };
    addEventListener('scroll', onScroll, true);
    addEventListener('resize', close);
    addEventListener('pointerdown', onPointer, true);
    return () => {
      removeEventListener('scroll', onScroll, true);
      removeEventListener('resize', close);
      removeEventListener('pointerdown', onPointer, true);
    };
  });
</script>

<button
  bind:this={trigger}
  {id}
  type="button"
  class="trigger"
  class:mono
  class:open
  role="combobox"
  aria-label={ariaLabel}
  aria-haspopup="listbox"
  aria-expanded={open}
  aria-controls={`${uid}-list`}
  aria-activedescendant={open && active >= 0 ? `${uid}-${active}` : undefined}
  {disabled}
  onclick={(e) => {
    // A keyboard "click" (detail 0) was already handled by onKeydown.
    if (e.detail === 0) return;
    if (open) close();
    else void show(selectedIndex);
  }}
  onkeydown={onKeydown}
  onblur={close}
>
  <span>{selectedLabel}</span>
  <ChevronDown size={14} aria-hidden="true" />
</button>

{#if open}
  <!-- Keyboard input stays on the combobox above; pointerdown keeps its focus. -->
  <ul
    bind:this={list}
    id={`${uid}-list`}
    class="list"
    role="listbox"
    aria-label={ariaLabel}
    style:top={`${top}px`}
    style:left={`${left}px`}
    style:min-width={`${minWidth}px`}
    onpointerdown={(e) => e.preventDefault()}
  >
    {#each options as option, i (option.value)}
      <!-- svelte-ignore a11y_click_events_have_key_events -->
      <li
        id={`${uid}-${i}`}
        role="option"
        aria-selected={i === selectedIndex}
        class:active={i === active}
        class:mono
        onpointerenter={() => (active = i)}
        onclick={() => choose(i)}
      >
        <span>{option.label}</span>
        {#if i === selectedIndex}
          <Check size={14} aria-hidden="true" />
        {/if}
      </li>
    {/each}
  </ul>
{/if}

<style>
  .trigger {
    display: inline-flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 5px 8px 5px 10px;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border-subtle);
    background: var(--bg-elevated);
    color: var(--text-primary);
    white-space: nowrap;
    cursor: pointer;
    transition: border-color 120ms ease, background 120ms ease;
  }

  .trigger :global(svg) {
    flex-shrink: 0;
    color: var(--text-secondary);
  }

  .trigger:hover:not(:disabled),
  .trigger.open {
    border-color: var(--border-strong);
    background: var(--bg-elevated-hover);
  }

  .trigger:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .list {
    position: fixed;
    z-index: 200;
    margin: 0;
    padding: 4px;
    list-style: none;
    width: max-content;
    max-width: calc(100vw - 16px);
    max-height: 280px;
    overflow-y: auto;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-md);
  }

  li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    padding: 6px 8px;
    border-radius: var(--radius-sm);
    color: var(--text-secondary);
    white-space: nowrap;
    cursor: pointer;
  }

  li.active {
    background: var(--bg-elevated-hover);
    color: var(--text-primary);
  }

  li[aria-selected='true'] {
    color: var(--text-primary);
    font-weight: 500;
  }

  li :global(svg) {
    color: var(--accent);
  }
</style>
