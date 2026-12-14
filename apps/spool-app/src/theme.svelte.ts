// Light / Dark / System theme manager (UX-09).
import type { ThemeMode } from './types';

const STORAGE_KEY = 'spool.theme';

function readStoredTheme(): ThemeMode {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === 'dark' || saved === 'light' || saved === 'system') return saved;
  } catch {
    // Ignore storage errors.
  }
  return 'system';
}

let themeMode = $state<ThemeMode>(readStoredTheme());

function resolveTheme(mode: ThemeMode): 'dark' | 'light' {
  if (mode === 'dark' || mode === 'light') return mode;
  if (typeof window !== 'undefined' && window.matchMedia('(prefers-color-scheme: light)').matches) {
    return 'light';
  }
  return 'dark';
}

export function getThemeMode(): ThemeMode {
  return themeMode;
}

export function setThemeMode(mode: ThemeMode): void {
  themeMode = mode;
  try {
    localStorage.setItem(STORAGE_KEY, mode);
  } catch {
    // Ignore storage errors.
  }
  applyTheme();
}

export function applyTheme(): void {
  if (typeof document === 'undefined') return;
  document.documentElement.dataset.theme = resolveTheme(themeMode);
}

export function watchSystemTheme(): () => void {
  applyTheme();
  if (typeof window === 'undefined') return () => {};
  const mq = window.matchMedia('(prefers-color-scheme: light)');
  const onChange = () => {
    if (themeMode === 'system') applyTheme();
  };
  mq.addEventListener('change', onChange);
  return () => mq.removeEventListener('change', onChange);
}
