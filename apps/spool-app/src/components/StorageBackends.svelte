<script lang="ts">
  import Copy from '@lucide/svelte/icons/copy';
  import KeyRound from '@lucide/svelte/icons/key-round';
  import Layers from '@lucide/svelte/icons/layers';
  import Lock from '@lucide/svelte/icons/lock';
  import LockOpen from '@lucide/svelte/icons/lock-open';
  import Trash2 from '@lucide/svelte/icons/trash-2';
  import { invoke } from '@tauri-apps/api/core';
  import { t } from '../i18n.svelte';
  import {
    type Upload,
    backendId,
    customRuleIndices,
    uploadOf,
    withUpload,
    withoutBackend,
  } from '../lib/storage';
  import type { Config, StorageBackendConfig, SyncRule } from '../types';
  import Dropdown from './Dropdown.svelte';

  // External storage (STO-02..STO-07) and when clips go there (STO-10), in
  // the settings' draft: saved with the other settings. Secrets go straight
  // to the OS keychain (PRV-03), never to the draft.

  type Kind = StorageBackendConfig['type'];

  let {
    storage = $bindable(),
    onToast,
    onAddedId,
  }: {
    storage: Config['storage'];
    onToast: (text: string, tone?: 'info' | 'success' | 'error') => void;
    onAddedId?: (id: string) => void | Promise<boolean>;
  } = $props();

  const KINDS: Kind[] = ['gdrive', 'onedrive', 'dropbox', 's3', 'webdav', 'sftp', 'local'];
  const OAUTH: Kind[] = ['gdrive', 'onedrive', 'dropbox'];

  const kindOptions = $derived(KINDS.map((kind) => ({ value: kind, label: t(`storage-kind-${kind}`) })));
  const uploadOptions = $derived(
    (['all', 'favorites', 'off'] as const).map((upload) => ({ value: upload, label: t(`storage-upload-${upload}`) })),
  );

  function emptyForm() {
    return {
      kind: 'gdrive' as Kind,
      name: '',
      endpoint: '',
      region: 'auto',
      bucket: '',
      accessKey: '',
      secretKey: '',
      username: '',
      password: '',
      keyPath: '',
      path: '',
      upload: 'all' as Upload,
      encrypt: false,
    };
  }

  let adding = $state(false);
  let form = $state(emptyForm());
  // The backend being tested or signed in, `new` for the one being added.
  let busy = $state<string | null>(null);

  // Client-side age encryption key state (STO-11).
  let encryptionPublicKey = $state<string | null>(null);
  let encryptionBusy = $state(false);
  let generatedRecoveryKey = $state<string | null>(null);
  let importingKey = $state(false);
  let importKeyText = $state('');

  const anyEncryptedBackend = $derived(storage.backends.some((b) => Boolean(b.encrypt)));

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

  const complete = $derived.by(() => {
    const filled = (value: string) => value.trim() !== '';
    switch (form.kind) {
      case 's3':
        return filled(form.bucket) && filled(form.accessKey) && filled(form.secretKey);
      case 'webdav':
        return filled(form.endpoint);
      case 'sftp':
        return filled(form.endpoint) && filled(form.username);
      case 'local':
        return filled(form.path);
      default:
        return true;
    }
  });

  function setUpload(id: string, name: string, upload: Upload) {
    storage.rules = withUpload(storage.rules, id, name, upload);
  }

  function fromForm(id: string, name: string): StorageBackendConfig {
    const base = { id, name, enabled: true, root: 'Spool', encrypt: form.encrypt };
    const optional = (value: string) => value.trim() || null;
    switch (form.kind) {
      case 's3':
        return {
          ...base,
          type: 's3',
          endpoint: optional(form.endpoint),
          region: form.region.trim() || 'auto',
          bucket: form.bucket.trim(),
          public_url: null,
          presign_expiry_secs: null,
          force_path_style: false,
        };
      case 'webdav':
        return { ...base, type: 'webdav', endpoint: form.endpoint.trim(), username: optional(form.username) };
      case 'sftp':
        return {
          ...base,
          type: 'sftp',
          endpoint: form.endpoint.trim(),
          user: form.username.trim(),
          key_path: optional(form.keyPath),
        };
      case 'local':
        return { ...base, type: 'local', path: form.path.trim() };
      default:
        return { ...base, type: form.kind, client_id: null };
    }
  }

  async function signIn(backend: StorageBackendConfig) {
    onToast(t('storage-sign-in-browser'), 'info');
    await invoke('storage_login', { backend: $state.snapshot(backend) });
  }

  async function add() {
    const name = form.name.trim() || t(`storage-kind-${form.kind}`);
    const id = backendId(name, form.kind, storage.backends.map((b) => b.id));
    const backend = fromForm(id, name);
    busy = 'new';
    try {
      switch (backend.type) {
        case 's3':
          await invoke('storage_set_s3', {
            backendId: backend.id,
            accessKeyId: form.accessKey.trim(),
            secretAccessKey: form.secretKey.trim(),
          });
          break;
        case 'webdav':
          if (form.password) await invoke('storage_set_webdav', { backendId: backend.id, password: form.password });
          break;
        case 'sftp':
          if (form.password) {
            const keyed = backend.key_path != null;
            await invoke('storage_set_sftp', {
              backendId: backend.id,
              password: keyed ? null : form.password,
              keyPassphrase: keyed ? form.password : null,
            });
          }
          break;
        case 'gdrive':
        case 'onedrive':
        case 'dropbox':
          await signIn(backend);
          break;
      }
      storage.backends.push(backend);
      setUpload(backend.id, name, form.upload);
      const saved = await onAddedId?.(backend.id);
      form = emptyForm();
      adding = false;
      if (saved !== false) {
        onToast(t('storage-added', { name }), 'success');
      }
    } catch (e) {
      onToast(t('storage-add-error', { error: String(e) }), 'error');
    } finally {
      busy = null;
    }
  }

  async function signInAgain(backend: StorageBackendConfig) {
    busy = backend.id;
    try {
      await signIn(backend);
      onToast(t('storage-signed-in', { name: backend.name }), 'success');
    } catch (e) {
      onToast(t('storage-sign-in-error', { error: String(e) }), 'error');
    } finally {
      busy = null;
    }
  }

  async function test(backend: StorageBackendConfig) {
    busy = backend.id;
    try {
      const count = await invoke<number>('storage_test', { backend: $state.snapshot(backend) });
      onToast(t('field-storage-test-ok', { count }), 'success');
    } catch (e) {
      onToast(t('field-storage-test-error', { error: String(e) }), 'error');
    } finally {
      busy = null;
    }
  }

  /** Out of the draft: its credentials leave the keychain once the settings are saved. */
  function remove(id: string) {
    storage.backends = storage.backends.filter((b) => b.id !== id);
    storage.rules = withoutBackend(storage.rules, id);
  }

  // Multi-destination & conditional sync rules (STO-10, STO-12).
  const backendIds = $derived(storage.backends.map((b) => b.id));
  const backendNameById = $derived(new Map(storage.backends.map((b) => [b.id, b.name])));
  const customRules = $derived(customRuleIndices(storage.rules, backendIds));

  const ruleKindOptions = $derived([
    { value: 'any', label: t('storage-rule-kind-any') },
    { value: 'clip', label: t('storage-rule-kind-clip') },
    { value: 'screenshot', label: t('storage-rule-kind-screenshot') },
  ]);

  function emptyRuleForm() {
    return {
      name: '',
      favoriteOnly: false,
      game: '',
      kind: 'any' as 'any' | 'clip' | 'screenshot',
      tags: '',
      targets: storage.backends.filter((b) => b.enabled).map((b) => b.id),
    };
  }

  let addingRule = $state(false);
  let ruleForm = $state(emptyRuleForm());

  function toggleRuleTarget(id: string) {
    if (ruleForm.targets.includes(id)) {
      ruleForm.targets = ruleForm.targets.filter((target) => target !== id);
    } else {
      ruleForm.targets = [...ruleForm.targets, id];
    }
  }

  function addCustomRule() {
    if (ruleForm.targets.length === 0) return;
    const tags = ruleForm.tags
      .split(',')
      .map((s) => s.trim())
      .filter((s) => s.length > 0);
    const defaultName = ruleForm.targets.map((id) => backendNameById.get(id) ?? id).join(' + ');
    const rule: SyncRule = {
      name: ruleForm.name.trim() || defaultName,
      enabled: true,
      when: {
        favorite: ruleForm.favoriteOnly ? true : null,
        game: ruleForm.game.trim() || null,
        kind: ruleForm.kind === 'any' ? null : ruleForm.kind,
        tags,
      },
      upload_to: [...ruleForm.targets],
    };
    storage.rules = [...storage.rules, rule];
    addingRule = false;
    ruleForm = emptyRuleForm();
  }

  function removeRuleAt(index: number) {
    storage.rules = storage.rules.filter((_, i) => i !== index);
  }

  function describeRuleConditions(rule: SyncRule): string {
    const parts: string[] = [];
    if (rule.when.favorite === true) parts.push(t('storage-upload-favorites'));
    if (rule.when.game) parts.push(rule.when.game);
    if (rule.when.kind === 'clip') parts.push(t('storage-rule-kind-clip'));
    if (rule.when.kind === 'screenshot') parts.push(t('storage-rule-kind-screenshot'));
    if (rule.when.tags?.length) parts.push(rule.when.tags.map((tag) => `#${tag}`).join(' '));
    return parts.length > 0 ? parts.join(' · ') : t('storage-upload-all');
  }
</script>

{#snippet field(id: string, label: string, key: Exclude<keyof typeof form, 'kind' | 'upload' | 'encrypt'>, type = 'text', placeholder = '')}
  <div class="field-row">
    <label for={id}>{label}</label>
    <input {id} class="input" {type} {placeholder} autocomplete="off" bind:value={form[key]} />
  </div>
{/snippet}

<div class="field-stack">
  <span class="label-caps">{t('field-storage-backends')}</span>
  {#if storage.backends.length === 0}
    <p class="hint">{t('field-storage-backends-empty')}</p>
  {/if}
  {#each storage.backends as backend (backend.id)}
    <div class="backend">
      <label class="toggle-row">
        <input type="checkbox" bind:checked={backend.enabled} />
        <span class="backend-name">
          {backend.name}
          <span class="meta">
            {t(`storage-kind-${backend.type}`)} · <span class="mono">{backend.id}</span>
            {#if backend.encrypt}
              · <span class="encrypted-tag">{t('storage-encrypt-badge')}</span>
            {/if}
          </span>
        </span>
      </label>
      <div class="actions">
        <button
          class="btn btn-sm btn-ghost btn-icon"
          class:encrypt-on={Boolean(backend.encrypt)}
          type="button"
          aria-pressed={Boolean(backend.encrypt)}
          aria-label={t('storage-encrypt-toggle', { name: backend.name })}
          title={t('storage-encrypt-toggle', { name: backend.name })}
          onclick={() => (backend.encrypt = !backend.encrypt)}
        >
          {#if backend.encrypt}
            <Lock size={15} strokeWidth={1.5} />
          {:else}
            <LockOpen size={15} strokeWidth={1.5} />
          {/if}
        </button>
        <Dropdown
          value={uploadOf(storage.rules, backend.id)}
          options={uploadOptions}
          onchange={(upload) => setUpload(backend.id, backend.name, upload)}
          ariaLabel={t('storage-upload')}
        />
        {#if OAUTH.includes(backend.type)}
          <button class="btn btn-sm" type="button" disabled={busy !== null} onclick={() => signInAgain(backend)}>
            {t('storage-sign-in')}
          </button>
        {/if}
        <button class="btn btn-sm" type="button" disabled={busy !== null} onclick={() => test(backend)}>
          {t('field-storage-test')}
        </button>
        <button
          class="btn btn-sm btn-ghost btn-icon"
          type="button"
          aria-label={t('storage-remove', { name: backend.name })}
          title={t('storage-remove', { name: backend.name })}
          onclick={() => remove(backend.id)}
        >
          <Trash2 size={16} strokeWidth={1.5} />
        </button>
      </div>
    </div>
  {/each}

  {#if adding}
    <div class="add-form">
      <div class="field-row">
        <label for="storage-kind">{t('storage-kind')}</label>
        <Dropdown id="storage-kind" bind:value={form.kind} options={kindOptions} />
      </div>
      {@render field('storage-name', t('storage-name'), 'name', 'text', t(`storage-kind-${form.kind}`))}
      {#if form.kind === 's3'}
        {@render field('storage-endpoint', t('storage-endpoint'), 'endpoint', 'url', 'https://…r2.cloudflarestorage.com')}
        <p class="hint">{t('storage-endpoint-s3-hint')}</p>
        {@render field('storage-region', t('storage-region'), 'region')}
        {@render field('storage-bucket', t('storage-bucket'), 'bucket')}
        {@render field('storage-access-key', t('storage-access-key'), 'accessKey')}
        {@render field('storage-secret-key', t('storage-secret-key'), 'secretKey', 'password')}
      {:else if form.kind === 'webdav'}
        {@render field('storage-endpoint', t('storage-endpoint'), 'endpoint', 'url', 'https://cloud.example.com/remote.php/dav/files/me')}
        {@render field('storage-username', t('storage-username'), 'username')}
        {@render field('storage-password', t('storage-password'), 'password', 'password')}
      {:else if form.kind === 'sftp'}
        {@render field('storage-endpoint', t('storage-sftp-endpoint'), 'endpoint', 'text', 'nas.local:22')}
        {@render field('storage-username', t('storage-username'), 'username')}
        {@render field('storage-key-path', t('storage-key-path'), 'keyPath', 'text', 'C:\\Users\\…\\.ssh\\id_ed25519')}
        {@render field('storage-password', t('storage-sftp-password'), 'password', 'password')}
      {:else if form.kind === 'local'}
        {@render field('storage-path', t('storage-path'), 'path', 'text', 'D:\\Backup\\Spool')}
      {:else}
        <p class="hint">{t('storage-oauth-hint')}</p>
      {/if}
      {#if form.kind !== 'local' && !OAUTH.includes(form.kind)}
        <p class="hint">{t('storage-secrets-hint')}</p>
      {/if}
      <div class="field-row">
        <label for="storage-upload">{t('storage-upload')}</label>
        <Dropdown id="storage-upload" bind:value={form.upload} options={uploadOptions} />
      </div>
      <label class="toggle-row">
        <input type="checkbox" bind:checked={form.encrypt} />
        <span class="backend-name">
          <span>{t('storage-encrypt')}</span>
          <span class="hint">{t('storage-encrypt-hint')}</span>
        </span>
      </label>
      <div class="form-actions">
        <button
          class="btn btn-sm btn-ghost"
          type="button"
          disabled={busy === 'new'}
          onclick={() => {
            form = emptyForm();
            adding = false;
          }}
        >
          {t('update-modal-cancel')}
        </button>
        <button class="btn btn-sm btn-primary" type="button" disabled={!complete || busy !== null} onclick={add}>
          {OAUTH.includes(form.kind) ? t('storage-sign-in') : t('storage-add-confirm')}
        </button>
      </div>
    </div>
  {:else}
    <div>
      <button class="btn btn-sm" type="button" onclick={() => (adding = true)}>{t('storage-add')}</button>
    </div>
  {/if}

  {#if storage.backends.length > 0}
    <div class="rules-section">
      <div class="rules-header">
        <span class="encryption-title">
          <Layers size={15} strokeWidth={1.5} />
          {t('storage-rules-title')}
        </span>
        {#if !addingRule}
          <button
            class="btn btn-sm"
            type="button"
            onclick={() => {
              ruleForm = emptyRuleForm();
              addingRule = true;
            }}
          >
            {t('storage-rule-add')}
          </button>
        {/if}
      </div>
      <p class="hint">{t('storage-rules-hint')}</p>

      {#each customRules as index (index)}
        {@const rule = storage.rules[index]}
        <div class="backend">
          <label class="toggle-row">
            <input type="checkbox" bind:checked={rule.enabled} />
            <span class="backend-name">
              {rule.name}
              <span class="meta">
                {describeRuleConditions(rule)} →
                {rule.upload_to.map((id) => backendNameById.get(id) ?? id).join(', ')}
              </span>
            </span>
          </label>
          <div class="actions">
            <button
              class="btn btn-sm btn-ghost btn-icon"
              type="button"
              aria-label={t('storage-rule-remove', { name: rule.name })}
              title={t('storage-rule-remove', { name: rule.name })}
              onclick={() => removeRuleAt(index)}
            >
              <Trash2 size={16} strokeWidth={1.5} />
            </button>
          </div>
        </div>
      {/each}

      {#if addingRule}
        <div class="add-form">
          <div class="field-row">
            <label for="rule-name">{t('storage-rule-name')}</label>
            <input
              id="rule-name"
              class="input"
              type="text"
              placeholder={t('storage-rule-name-placeholder')}
              autocomplete="off"
              bind:value={ruleForm.name}
            />
          </div>
          <div class="field-row">
            <span class="rule-field-label">{t('storage-rule-destinations')}</span>
            <div class="target-list">
              {#each storage.backends as backend (backend.id)}
                <label class="target-chip">
                  <input
                    type="checkbox"
                    checked={ruleForm.targets.includes(backend.id)}
                    onchange={() => toggleRuleTarget(backend.id)}
                  />
                  <span>{backend.name}</span>
                </label>
              {/each}
            </div>
          </div>
          <label class="toggle-row">
            <input type="checkbox" bind:checked={ruleForm.favoriteOnly} />
            <span>{t('storage-upload-favorites')}</span>
          </label>
          <div class="field-row">
            <label for="rule-game">{t('storage-rule-game')}</label>
            <input
              id="rule-game"
              class="input"
              type="text"
              placeholder={t('storage-rule-game-placeholder')}
              autocomplete="off"
              bind:value={ruleForm.game}
            />
          </div>
          <div class="field-row">
            <label for="rule-kind">{t('storage-rule-kind')}</label>
            <Dropdown id="rule-kind" bind:value={ruleForm.kind} options={ruleKindOptions} />
          </div>
          <div class="field-row">
            <label for="rule-tags">{t('storage-rule-tags')}</label>
            <input
              id="rule-tags"
              class="input"
              type="text"
              placeholder={t('storage-rule-tags-placeholder')}
              autocomplete="off"
              bind:value={ruleForm.tags}
            />
          </div>
          <div class="form-actions">
            <button
              class="btn btn-sm btn-ghost"
              type="button"
              onclick={() => {
                addingRule = false;
              }}
            >
              {t('update-modal-cancel')}
            </button>
            <button
              class="btn btn-sm btn-primary"
              type="button"
              disabled={ruleForm.targets.length === 0}
              onclick={addCustomRule}
            >
              {t('storage-rule-save')}
            </button>
          </div>
        </div>
      {/if}
    </div>
  {/if}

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
</div>

<style>
  .field-stack {
    display: flex;
    flex-direction: column;
    gap: 10px;
  }

  .field-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
  }

  .field-row .input {
    width: 320px;
  }

  .toggle-row {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    cursor: pointer;
    min-width: 0;
  }

  .toggle-row input[type='checkbox'] {
    margin-top: 2px;
    width: 15px;
    height: 15px;
    accent-color: var(--accent);
    cursor: pointer;
  }

  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-secondary);
  }

  .backend {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    box-shadow: var(--shadow-surface);
    transition: border-color 140ms var(--ease-fluid);
  }

  .backend:hover {
    border-color: var(--border-strong);
  }

  .backend-name {
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-wrap: anywhere;
  }

  .meta {
    font-size: 12px;
    color: var(--text-secondary);
  }

  .mono {
    font-family: var(--font-mono);
    font-variant-numeric: tabular-nums;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
  }

  .add-form {
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 14px;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-lg);
    background: var(--bg-surface);
    box-shadow: var(--shadow-surface);
  }

  .form-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .encrypted-tag {
    color: var(--accent);
    font-weight: 500;
  }

  .encrypt-on {
    color: var(--accent);
  }

  .encryption-card,
  .rules-section {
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

  .encryption-header,
  .rules-header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
  }

  .rule-field-label {
    color: var(--text-secondary);
  }

  .target-list {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    justify-content: flex-end;
    max-width: 320px;
  }

  .target-chip {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 4px 8px;
    border: 1px solid var(--border-subtle);
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    font-size: 12px;
    cursor: pointer;
    transition: border-color 120ms var(--ease-fluid);
  }

  .target-chip:hover {
    border-color: var(--border-strong);
  }

  .target-chip input[type='checkbox'] {
    width: 14px;
    height: 14px;
    accent-color: var(--accent);
  }

  .encryption-title {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    font-weight: 600;
    color: var(--text-primary);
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
</style>
