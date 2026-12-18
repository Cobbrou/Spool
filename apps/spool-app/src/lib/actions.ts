// Actions on one item that the inspector and the library's context menu share.
import { invoke } from '@tauri-apps/api/core';
import { t } from '../i18n.svelte';
import type { Item } from '../types';

type Toast = (text: string, tone?: 'info' | 'success' | 'error') => void;

/** Duration (ms) the two-step delete button stays armed before resetting. */
export const DELETE_CONFIRM_MS = 4000;

/** Puts the item's file on the clipboard (SHR-01). Returns true on success. */
export async function copyItem(item: Item, toast: Toast): Promise<boolean> {
  try {
    await invoke('copy', { path: item.path });
    toast(t('copy-done'), 'success');
    return true;
  } catch (e) {
    toast(t('copy-error', { error: String(e) }), 'error');
    return false;
  }
}

/** Opens the folder holding the item, with it selected. */
export async function openItemFolder(item: Item, toast: Toast) {
  try {
    await invoke('open_folder', { path: item.path });
  } catch (e) {
    toast(String(e), 'error');
  }
}

/** Copies a synced clip's share link to the clipboard (SHR-02). */
export async function shareClipLink(item: Item, toast: Toast, backendId: string | null = null) {
  try {
    const url = await invoke<string>('storage_share_link', { clipId: item.id, backendId });
    await navigator.clipboard.writeText(url);
    toast(t('share-link-copied'), 'success');
  } catch (e) {
    toast(t('share-link-error', { error: String(e) }), 'error');
  }
}
