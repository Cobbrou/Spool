<script lang="ts">
  import type { Snippet } from 'svelte';
  import { cn } from '../../lib/cn';

  // Fluid Functionalism proximity hover list: glides a soft highlight pill
  // behind whichever `[data-proximity-item]` is under the pointer.
  let {
    class: className,
    children,
  }: {
    class?: string;
    children?: Snippet;
  } = $props();

  let container = $state<HTMLDivElement>();
  let pillTop = $state(0);
  let pillHeight = $state(0);
  let visible = $state(false);

  function updateFromTarget(target: EventTarget | null) {
    if (!container || !(target instanceof Element)) return;
    const item = target.closest<HTMLElement>('[data-proximity-item]');
    if (!item || !container.contains(item)) return;
    const containerRect = container.getBoundingClientRect();
    const itemRect = item.getBoundingClientRect();
    pillTop = itemRect.top - containerRect.top;
    pillHeight = itemRect.height;
    visible = true;
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  bind:this={container}
  class={cn('relative flex flex-col gap-0.5', className)}
  onpointermove={(e) => updateFromTarget(e.target)}
  onpointerleave={() => (visible = false)}
  onfocusin={(e) => updateFromTarget(e.target)}
  onfocusout={(e) => {
    if (!container?.contains(e.relatedTarget as Node | null)) visible = false;
  }}
>
  <div
    aria-hidden="true"
    class={cn(
      'pointer-events-none absolute inset-x-0 top-0 rounded-md bg-elevated-hover transition-all duration-150 ease-fluid',
      visible ? 'opacity-100' : 'opacity-0',
    )}
    style:transform={`translateY(${pillTop}px)`}
    style:height={`${pillHeight}px`}
  ></div>
  {@render children?.()}
</div>
