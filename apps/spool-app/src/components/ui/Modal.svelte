<script lang="ts">
  import type { Snippet } from 'svelte';
  import { onMount } from 'svelte';
  import { cn } from '../../lib/cn';

  let {
    labelledBy,
    maxWidth = 'md',
    dismissible = true,
    onClose,
    class: className,
    children,
  }: {
    labelledBy: string;
    maxWidth?: 'sm' | 'md' | 'lg';
    dismissible?: boolean;
    onClose?: () => void;
    class?: string;
    children?: Snippet;
  } = $props();

  let dialogEl = $state<HTMLDivElement>();

  const widthClass = $derived(
    maxWidth === 'sm' ? 'max-w-md' : maxWidth === 'lg' ? 'max-w-2xl' : 'max-w-lg',
  );

  onMount(() => {
    const first = dialogEl?.querySelector<HTMLElement>(
      'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])',
    );
    first?.focus();
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && dismissible && onClose) {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === 'Tab' && dialogEl) {
      const focusable = Array.from(
        dialogEl.querySelectorAll<HTMLElement>(
          'button:not([disabled]), input:not([disabled]), a[href], [tabindex]:not([tabindex="-1"])',
        ),
      );
      if (focusable.length === 0) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<!-- Positioned below the 40px custom title bar so window controls stay usable. -->
<div
  class="fixed inset-x-0 bottom-0 top-10 z-50 grid place-items-center bg-backdrop p-5 backdrop-blur-xs"
  role="dialog"
  aria-modal="true"
  aria-labelledby={labelledBy}
>
  <div
    bind:this={dialogEl}
    class={cn(
      'animate-modal w-full overflow-hidden rounded-xl border border-strong bg-elevated shadow-modal',
      widthClass,
      className,
    )}
  >
    {@render children?.()}
  </div>
</div>
