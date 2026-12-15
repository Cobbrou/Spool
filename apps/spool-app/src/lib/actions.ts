// Actions on one item that the inspector and the library's context menu share.
import { invoke } from '@tauri-apps/api/core';
import { t } from '../i18n.svelte';
import type { Item } from '../types';

type Toast = (text: string, tone?: 'info' | 'success' | 'error') => void;

/** Puts the item's file on the clipboard (SHR-01). */
export async function copyItem(item: Item, toast: Toast) {
  try {
    await invoke('copy', { path: item.path });
    toast(t('copy-done'), 'success');
  } catch (e) {
    toast(t('copy-error', { error: String(e) }), 'error');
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
