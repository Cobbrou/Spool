<script lang="ts">
  import type { Snippet } from 'svelte';
  import { cn } from '../../lib/cn';

  let {
    class: className,
    children,
  }: {
    class?: string;
    children?: Snippet;
  } = $props();
</script>

<div class={cn('rounded-lg border border-subtle bg-surface shadow-surface', className)}>
  {@render children?.()}
</div>
