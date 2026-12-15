<script lang="ts">
  import X from '@lucide/svelte/icons/x';
  import { t } from '../i18n.svelte';
  import type { ToastMessage } from '../types';

  let { toasts, onDismiss }: { toasts: ToastMessage[]; onDismiss: (id: number) => void } = $props();
</script>

{#if toasts.length > 0}
  <div class="toast-stack" role="region" aria-live="polite" aria-label={t('toast-region')}>
    {#each toasts as toast (toast.id)}
      <div class="toast toast-{toast.tone}" role={toast.tone === 'error' ? 'alert' : 'status'}>
        <span class="dot" aria-hidden="true"></span>
        <span class="text">{toast.text}</span>
        <button class="close" onclick={() => onDismiss(toast.id)} aria-label={t('toast-dismiss')}><X size={14} /></button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .toast-stack {
    position: fixed;
    right: 20px;
    bottom: 20px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    z-index: 100;
    max-width: 360px;
    pointer-events: none;
  }

  .toast {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 10px 14px;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    box-shadow: var(--shadow-md);
    color: var(--text-primary);
    pointer-events: auto;
    animation: toast-in 160ms ease-out;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex-shrink: 0;
    background: var(--accent);
  }

  .toast-success .dot {
    background: var(--status-live);
  }

  .toast-error .dot {
    background: var(--status-danger);
  }

  .toast-error {
    border-color: var(--status-danger);
  }

  .text {
    flex: 1;
    font-size: 13px;
  }

  .close {
    border: 0;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    padding: 0 4px;
    font-size: 16px;
    line-height: 1;
    border-radius: 4px;
  }

  .close:hover {
    color: var(--text-primary);
    background: var(--bg-elevated-hover);
  }

  @keyframes toast-in {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
    to {
      opacity: 1;
      transform: translateY(0);
    }
  }
</style>
