<script lang="ts">
  import type { HTMLInputAttributes } from 'svelte/elements';
  import { cn } from '../../lib/cn';

  type Props = HTMLInputAttributes & {
    value?: string | number;
    mono?: boolean;
    ref?: HTMLInputElement;
    class?: string;
  };

  let {
    value = $bindable(),
    mono = false,
    ref = $bindable<HTMLInputElement | undefined>(undefined),
    class: className,
    ...rest
  }: Props = $props();
</script>

<input
  bind:this={ref}
  bind:value
  class={cn(
    'h-8 w-full rounded-md border border-subtle bg-elevated px-2.5 text-sm text-foreground placeholder:text-muted transition-colors duration-150 ease-fluid hover:border-strong disabled:opacity-45 disabled:cursor-not-allowed',
    mono && 'font-mono tabular-nums',
    className,
  )}
  {...rest}
/>
