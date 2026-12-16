<script lang="ts">
  import { invoke } from '@tauri-apps/api/core';
  import { listen, type UnlistenFn } from '@tauri-apps/api/event';
  import { onMount } from 'svelte';
  import { t } from '../i18n.svelte';
  import type { AvailableUpdate, UpdateProgress } from '../types';
  import Button from './ui/Button.svelte';
  import Modal from './ui/Modal.svelte';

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
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  });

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

<Modal labelledBy="update-modal-title" maxWidth="sm" dismissible={!installing} {onClose}>
  <header class="px-5 pt-5 pb-2">
    <h2 id="update-modal-title" class="m-0 text-lg font-semibold text-foreground">
      {t('update-modal-title', { version: update.version })}
    </h2>
  </header>

  <div class="flex flex-col gap-3.5 px-5 pt-2 pb-5">
    <p class="m-0 text-sm text-secondary">{t('update-modal-body')}</p>

    {#if installing}
      <div class="flex flex-col gap-1.5" role="status" aria-live="polite">
        <span class="font-mono text-xs tabular-nums text-foreground">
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
        <div class="h-2 overflow-hidden rounded-full border border-subtle bg-surface">
          <div
            class="h-full bg-accent transition-all duration-150 ease-fluid"
            class:indeterminate={percent === null}
            style:width={percent !== null ? `${percent}%` : undefined}
          ></div>
        </div>
      </div>
    {/if}

    {#if error}
      <p class="m-0 rounded-md border border-danger bg-danger-soft px-3 py-2 text-xs text-danger" role="alert">
        {error}
      </p>
    {/if}
  </div>

  <footer class="flex justify-end gap-2 border-t border-subtle bg-surface px-5 py-3.5">
    <Button variant="default" size="sm" onclick={onClose} disabled={installing}>
      {t('update-modal-cancel')}
    </Button>
    <Button variant="primary" size="sm" onclick={confirmInstall} disabled={installing}>
      {installing ? t('update-modal-downloading') : t('update-modal-confirm')}
    </Button>
  </footer>
</Modal>

<style>
  .indeterminate {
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
</style>
