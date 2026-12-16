<script lang="ts">
  import type { Snippet } from 'svelte';
  import { cn } from '../../lib/cn';

  let {
    class: className,
    title,
    dragRegion = false,
    children,
  }: {
    class?: string;
    title?: string;
    dragRegion?: boolean;
    children?: Snippet;
  } = $props();
</script>

<kbd
  {title}
  data-tauri-drag-region={dragRegion ? '' : undefined}
  class={cn(
    'inline-flex items-center rounded-sm border border-subtle border-b-2 bg-elevated px-1.5 py-0.5 font-mono text-2xs tabular-nums text-secondary select-none leading-none',
    className,
  )}
>
  {@render children?.()}
</kbd>
