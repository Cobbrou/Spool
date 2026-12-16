<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { t } from '../i18n.svelte';
  import { cn } from '../lib/cn';
  import type { ToastMessage } from '../types';

  let { toasts, onDismiss }: { toasts: ToastMessage[]; onDismiss: (id: number) => void } = $props();
</script>

{#if toasts.length > 0}
  <div
    class="pointer-events-none fixed right-5 bottom-5 z-50 flex max-w-sm flex-col gap-2"
    role="region"
    aria-live="polite"
    aria-label={t('toast-region')}
  >
    {#each toasts as toast (toast.id)}
      <div
        class={cn(
          'animate-toast pointer-events-auto flex items-center gap-2.5 rounded-lg border bg-elevated px-3.5 py-2.5 text-sm text-foreground shadow-popover',
          toast.tone === 'error' ? 'border-danger' : 'border-strong',
        )}
        role={toast.tone === 'error' ? 'alert' : 'status'}
      >
        <span
          class={cn(
            'size-2 shrink-0 rounded-full',
            toast.tone === 'success' && 'bg-live',
            toast.tone === 'error' && 'bg-danger',
            toast.tone === 'info' && 'bg-accent',
          )}
          aria-hidden="true"
        ></span>
        <span class="flex-1 text-pretty">{toast.text}</span>
        <button
          type="button"
          class="grid size-6 shrink-0 cursor-pointer place-items-center rounded-sm text-muted transition-colors duration-150 hover:bg-elevated-hover hover:text-foreground"
          onclick={() => onDismiss(toast.id)}
          aria-label={t('toast-dismiss')}
        >
          <X size={14} />
        </button>
      </div>
    {/each}
  </div>
{/if}
