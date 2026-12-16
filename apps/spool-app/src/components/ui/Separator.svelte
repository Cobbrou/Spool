<script lang="ts">
  import { cn } from '../../lib/cn';

  let {
    orientation = 'horizontal',
    class: className,
  }: {
    orientation?: 'horizontal' | 'vertical';
    class?: string;
  } = $props();
</script>

<div
  role="separator"
  aria-orientation={orientation}
  class={cn(
    'shrink-0 bg-subtle',
    orientation === 'horizontal' ? 'h-px w-full' : 'w-px h-full',
    className,
  )}
></div>
