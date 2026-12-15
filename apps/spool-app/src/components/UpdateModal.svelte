<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { t } from '../i18n.svelte';
  import type { AvailableUpdate, UpdateProgress } from '../types';

  let {
    update,
    onClose,
    onToast,
  }: {
    update: AvailableUpdate;
    onClose: () => void;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  let installing = $state(false);
  let downloaded = $state(0);
  let total = $state<number | null>(null);
  let error = $state<string | null>(null);
  let modalEl = $state<HTMLDivElement | undefined>(undefined);

  const percent = $derived(
    total && total > 0 ? Math.min(100, Math.round((downloaded / total) * 100)) : null,
  );

  function formatMb(bytes: number): string {
    return t('update-modal-mb', { mb: (bytes / (1024 * 1024)).toFixed(1) });
  }

  onMount(() => {
    let cancelled = false;
    let unlisten: UnlistenFn | null = null;
    void listen<UpdateProgress>('update-progress', (event) => {
      downloaded = event.payload.downloaded;
      total = event.payload.total;
    }).then((fn) => {
      if (cancelled) fn();
      else unlisten = fn;
    });
    const firstBtn = modalEl?.querySelector<HTMLElement>('button:not([disabled])');
    firstBtn?.focus();
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  });

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && !installing) {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === 'Tab' && modalEl) {
      const focusable = Array.from(
        modalEl.querySelectorAll<HTMLElement>('button:not([disabled]), [tabindex]:not([tabindex="-1"])'),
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

  async function confirmInstall() {
    installing = true;
    error = null;
    downloaded = 0;
    total = null;
    try {
      await invoke('install_update');
    } catch (e) {
      const msg = String(e);
      error = t('update-install-error', { error: msg });
      onToast(error, 'error');
      installing = false;
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

<div class="backdrop" role="dialog" aria-modal="true" aria-labelledby="update-modal-title">
  <div class="modal" bind:this={modalEl}>
    <header class="modal-header">
      <h2 id="update-modal-title">{t('update-modal-title', { version: update.version })}</h2>
    </header>

    <div class="modal-body">
      <p class="body-text">{t('update-modal-body')}</p>

      {#if installing}
        <div class="progress-block" role="status" aria-live="polite">
          <span class="progress-label">
            {#if percent !== null && total !== null}
              {t('update-modal-progress', {
                percent,
                downloaded: formatMb(downloaded),
                total: formatMb(total),
              })}
            {:else}
              {t('update-modal-downloading')}
            {/if}
          </span>
          <div class="bar">
            <div
              class="bar-fill"
              class:indeterminate={percent === null}
              style={percent !== null ? `width:${percent}%` : undefined}
            ></div>
          </div>
        </div>
      {/if}

      {#if error}
        <p class="error-box" role="alert">{error}</p>
      {/if}
    </div>

    <footer class="modal-footer">
      <button class="btn" onclick={onClose} disabled={installing}>
        {t('update-modal-cancel')}
      </button>
      <button class="btn btn-primary" onclick={confirmInstall} disabled={installing}>
        {installing ? t('update-modal-downloading') : t('update-modal-confirm')}
      </button>
    </footer>
  </div>
</div>

<style>
  .backdrop {
    position: fixed;
    /* Below the title bar, which keeps its window controls. */
    inset: 40px 0 0;
    background: rgba(0, 0, 0, 0.6);
    backdrop-filter: blur(6px);
    display: grid;
    place-items: center;
    padding: 20px;
    z-index: 95;
  }

  .modal {
    width: 100%;
    max-width: 460px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-lg);
    overflow: hidden;
  }

  .modal-header {
    padding: 18px 22px 8px;
  }

  .modal-header h2 {
    margin: 0;
    font-size: 17px;
  }

  .modal-body {
    padding: 8px 22px 20px;
    display: flex;
    flex-direction: column;
    gap: 14px;
  }

  .body-text {
    margin: 0;
    font-size: 13.5px;
    color: var(--text-secondary);
  }

  .progress-block {
    display: flex;
    flex-direction: column;
    gap: 6px;
  }

  .progress-label {
    font-size: 12.5px;
    color: var(--text-primary);
    font-variant-numeric: tabular-nums;
  }

  .bar {
    height: 8px;
    border-radius: var(--radius-pill);
    background: var(--bg-surface);
    border: 1px solid var(--border-subtle);
    overflow: hidden;
  }

  .bar-fill {
    height: 100%;
    background: var(--accent);
    transition: width 150ms ease;
  }

  .bar-fill.indeterminate {
    width: 40%;
    animation: slide 1.1s ease-in-out infinite;
  }

  @keyframes slide {
    0% {
      transform: translateX(-100%);
    }
    100% {
      transform: translateX(300%);
    }
  }

  .error-box {
    margin: 0;
    padding: 10px 12px;
    border-radius: var(--radius-sm);
    background: var(--status-danger-soft);
    color: var(--status-danger);
    font-size: 12.5px;
  }

  .modal-footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    padding: 14px 22px;
    border-top: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }
</style>
