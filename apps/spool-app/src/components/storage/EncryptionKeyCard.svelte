<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../../i18n.svelte';

  let {
    anyEncryptedBackend,
    onToast,
  }: {
    anyEncryptedBackend: boolean;
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
  } = $props();

  // Client-side age encryption key state (STO-11).
  let encryptionPublicKey = $state<string | null>(null);
  let encryptionBusy = $state(false);
  let generatedRecoveryKey = $state<string | null>(null);
  let importingKey = $state(false);
  let importKeyText = $state('');

  $effect(() => {
    invoke<string | null>('storage_encryption_status')
      .then((key) => {
        encryptionPublicKey = key;
      })
      .catch(() => {
        encryptionPublicKey = null;
      });
  });

  async function generateKey() {
    encryptionBusy = true;
    try {
      const res = await invoke<{ public_key: string; recovery_key: string }>('storage_encryption_generate');
      encryptionPublicKey = res.public_key;
      generatedRecoveryKey = res.recovery_key;
      importingKey = false;
      onToast(t('storage-encryption-generated'), 'success');
    } catch (e) {
      onToast(t('storage-encryption-error', { error: String(e) }), 'error');
    } finally {
      encryptionBusy = false;
    }
  }

  async function copyRecoveryKey(explicit?: string) {
    encryptionBusy = true;
    try {
      const text = explicit ?? (await invoke<string>('storage_encryption_export'));
      await navigator.clipboard.writeText(text);
      onToast(t('storage-encryption-copied'), 'success');
    } catch (e) {
      onToast(t('storage-encryption-error', { error: String(e) }), 'error');
    } finally {
      encryptionBusy = false;
    }
  }

  async function importKey() {
    if (!importKeyText.trim()) return;
    encryptionBusy = true;
    try {
      const pubkey = await invoke<string>('storage_encryption_import', { key: importKeyText });
      encryptionPublicKey = pubkey;
      generatedRecoveryKey = null;
      importKeyText = '';
      importingKey = false;
      onToast(t('storage-encryption-imported'), 'success');
    } catch (e) {
      onToast(t('storage-encryption-error', { error: String(e) }), 'error');
    } finally {
      encryptionBusy = false;
    }
  }
</script>

<div class="encryption-card">
  <div class="encryption-header">
    <span class="encryption-title">
      <KeyRound size={15} strokeWidth={1.5} />
      {t('storage-encryption-title')}
    </span>
    <div class="actions">
      {#if encryptionPublicKey}
        <button
          class="btn btn-sm"
          type="button"
          disabled={encryptionBusy}
          onclick={() => copyRecoveryKey()}
        >
          <Copy size={14} strokeWidth={1.5} />
          {t('storage-encryption-copy-recovery')}
        </button>
      {:else}
        <button
          class="btn btn-sm btn-primary"
          type="button"
          disabled={encryptionBusy}
          onclick={generateKey}
        >
          {t('storage-encryption-generate')}
        </button>
      {/if}
      <button
        class="btn btn-sm btn-ghost"
        type="button"
        disabled={encryptionBusy}
        onclick={() => {
          importingKey = !importingKey;
          importKeyText = '';
        }}
      >
        {t('storage-encryption-import')}
      </button>
    </div>
  </div>

  {#if encryptionPublicKey}
    <p class="meta">
      {t('storage-encryption-public-key')}: <span class="mono pubkey">{encryptionPublicKey}</span>
    </p>
  {:else if anyEncryptedBackend}
    <p class="warning">{t('storage-encryption-missing-warning')}</p>
  {:else}
    <p class="hint">{t('storage-encryption-none')}</p>
  {/if}

  {#if generatedRecoveryKey}
    <div class="recovery-box">
      <p class="warning">{t('storage-encryption-recovery-warning')}</p>
      <pre class="recovery-pre mono">{generatedRecoveryKey}</pre>
      <div class="form-actions">
        <button
          class="btn btn-sm"
          type="button"
          onclick={() => copyRecoveryKey(generatedRecoveryKey ?? undefined)}
        >
          <Copy size={14} strokeWidth={1.5} />
          {t('storage-encryption-copy-recovery')}
        </button>
        <button
          class="btn btn-sm btn-primary"
          type="button"
          onclick={() => (generatedRecoveryKey = null)}
        >
          {t('storage-encryption-dismiss')}
        </button>
      </div>
    </div>
  {/if}

  {#if importingKey}
    <div class="import-box">
      <textarea
        class="input mono import-textarea"
        rows="3"
        placeholder={t('storage-encryption-import-placeholder')}
        bind:value={importKeyText}
      ></textarea>
      <div class="form-actions">
        <button
          class="btn btn-sm btn-ghost"
          type="button"
          disabled={encryptionBusy}
          onclick={() => {
            importingKey = false;
            importKeyText = '';
          }}
        >
          {t('update-modal-cancel')}
        </button>
        <button
          class="btn btn-sm btn-primary"
          type="button"
          disabled={encryptionBusy || !importKeyText.trim()}
          onclick={importKey}
        >
          {t('storage-encryption-import-confirm')}
        </button>
      </div>
    </div>
  {/if}
</div>

<style>
  .encryption-card {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin-top: 4px;
    padding: 12px 14px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: var(--shadow-surface);
  }

  .encryption-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .encryption-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
    color: var(--text-primary);
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .meta {
    font-size: 11px;
    color: var(--text-secondary);
    margin: 0;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .pubkey {
    overflow-wrap: anywhere;
  }

  .warning {
    margin: 0;
    font-size: 12px;
    color: var(--status-danger);
  }

  .recovery-box,
  .import-box {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 8px;
    border-top: 1px solid var(--border-subtle);
  }

  .recovery-pre {
    margin: 0;
    padding: 10px 12px;
    font-size: 11px;
    line-height: 1.5;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-canvas);
    color: var(--text-primary);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: all;
  }

  .import-textarea {
    width: 100%;
    resize: vertical;
    font-size: 12px;
  }

  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }
</style>
