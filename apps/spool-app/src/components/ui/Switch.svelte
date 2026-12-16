<script lang="ts">
  import { cn } from '../../lib/cn';

  let {
    checked = $bindable(false),
    disabled = false,
    id,
    ariaLabel,
    onchange,
    class: className,
  }: {
    checked?: boolean;
    disabled?: boolean;
    id?: string;
    ariaLabel?: string;
    onchange?: (checked: boolean) => void;
    class?: string;
  } = $props();

  function toggle() {
    if (disabled) return;
    checked = !checked;
    onchange?.(checked);
  }
</script>

<button
  {id}
  type="button"
  role="switch"
  aria-checked={checked}
  aria-label={ariaLabel}
  {disabled}
  onclick={toggle}
  class={cn(
    'relative inline-flex h-5 w-9 shrink-0 items-center rounded-full border p-0.5 cursor-pointer select-none transition-colors duration-150 ease-fluid disabled:opacity-45 disabled:cursor-not-allowed',
    checked ? 'border-accent bg-accent' : 'border-strong bg-elevated hover:bg-elevated-hover',
    className,
  )}
>
  <span
    aria-hidden="true"
    class={cn(
      'block size-3.5 rounded-full transition-transform duration-150 ease-fluid',
      checked ? 'translate-x-4 bg-accent-foreground' : 'translate-x-0 bg-secondary',
    )}
  ></span>
</button>
