<script lang="ts">
  // A tag field that suggests the library's tags as you type (LIB-13), in the
  // WAI-ARIA combobox pattern with a list: focus stays in the field, arrows
  // pick a suggestion announced through aria-activedescendant, Enter adds it
  // (or the text typed when none is picked), Escape closes the list.
  import { tick } from 'svelte';
  import { cn } from '../lib/cn';

  let {
    suggestions,
    exclude = [],
    placeholder,
    ariaLabel,
    disabled = false,
    onAdd,
  }: {
    /// Every tag of the library, most used first.
    suggestions: string[];
    /// Tags not to suggest: those the item already has.
    exclude?: string[];
    placeholder: string;
    ariaLabel: string;
    disabled?: boolean;
    onAdd: (tag: string) => void | Promise<void>;
  } = $props();

  const MAX_SHOWN = 8;
  const uid = $props.id();
  let text = $state('');
  let open = $state(false);
  let active = $state(-1);

  const matches = $derived.by(() => {
    const needle = text.trim().toLowerCase();
    if (!needle) return [];
    const taken = new Set(exclude.map((tag) => tag.toLowerCase()));
    const found = suggestions.filter((tag) => !taken.has(tag.toLowerCase()) && tag.toLowerCase().includes(needle));
    // Tags that start with the text first, each group in the library's order.
    return [
      ...found.filter((tag) => tag.toLowerCase().startsWith(needle)),
      ...found.filter((tag) => !tag.toLowerCase().startsWith(needle)),
    ].slice(0, MAX_SHOWN);
  });
  const expanded = $derived(open && matches.length > 0);

  async function add(tag: string) {
    const cleaned = tag.trim().replace(/^#/, '');
    if (!cleaned) return;
    text = '';
    open = false;
    active = -1;
    await onAdd(cleaned);
    await tick();
  }

  function onKeydown(e: KeyboardEvent) {
    switch (e.key) {
      case 'ArrowDown':
        if (matches.length === 0) return;
        open = true;
        active = active >= matches.length - 1 ? 0 : active + 1;
        break;
      case 'ArrowUp':
        if (matches.length === 0) return;
        open = true;
        active = active <= 0 ? matches.length - 1 : active - 1;
        break;
      case 'Enter':
        void add(expanded && active >= 0 ? matches[active] : text);
        break;
      case 'Escape':
        if (!expanded) return;
        open = false;
        active = -1;
        break;
      default:
        return;
    }
    e.preventDefault();
    e.stopPropagation();
  }
</script>

<div class="relative min-w-0 flex-1">
  <input
    class="h-8 w-full rounded-md border border-subtle bg-elevated px-2.5 text-sm text-foreground placeholder:text-muted transition-colors duration-150 ease-fluid hover:border-strong disabled:cursor-not-allowed disabled:opacity-45"
    type="text"
    role="combobox"
    aria-label={ariaLabel}
    aria-autocomplete="list"
    aria-expanded={expanded}
    aria-controls={`${uid}-list`}
    aria-activedescendant={expanded && active >= 0 ? `${uid}-${active}` : undefined}
    autocomplete="off"
    spellcheck="false"
    maxlength="48"
    {placeholder}
    {disabled}
    bind:value={text}
    oninput={() => {
      open = true;
      active = -1;
    }}
    onkeydown={onKeydown}
    onblur={() => (open = false)}
  />
  <ul
    id={`${uid}-list`}
    class="animate-popover absolute inset-x-0 top-full z-40 mt-1 origin-top list-none rounded-lg border border-strong bg-elevated p-1 shadow-popover"
    role="listbox"
    aria-label={ariaLabel}
    hidden={!expanded}
  >
    {#each matches as tag, i (tag)}
      <!-- svelte-ignore a11y_click_events_have_key_events: keys stay on the combobox -->
      <li
        id={`${uid}-${i}`}
        role="option"
        aria-selected={i === active}
        class={cn(
          'cursor-pointer break-all rounded-sm px-2 py-1 text-sm select-none transition-colors duration-100',
          i === active ? 'bg-elevated-hover text-foreground' : 'text-secondary',
        )}
        onpointerdown={(e) => e.preventDefault()}
        onpointerenter={() => (active = i)}
        onclick={() => void add(tag)}
      >
        #{tag}
      </li>
    {/each}
  </ul>
</div>
