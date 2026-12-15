// Reactive Fluent i18n (UX-08): supports automatic browser locale, English, and French.
import { FluentBundle, FluentResource, type FluentVariable } from '@fluent/bundle';
import en from '../../../locales/en/app.ftl?raw';
import fr from '../../../locales/fr/app.ftl?raw';

export const SOURCES: Record<string, string> = { en, fr };
export type LocaleMode = 'auto' | 'en' | 'fr';

const STORAGE_KEY = 'spool.locale';

function detectLocale(): 'en' | 'fr' {
  const nav = typeof navigator !== 'undefined' ? navigator.language : 'en';
  const base = nav.split('-')[0];
  return base === 'fr' ? 'fr' : 'en';
}

function readStoredMode(): LocaleMode {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved === 'en' || saved === 'fr' || saved === 'auto') return saved;
  } catch {
    // Ignore storage errors in restricted environments.
  }
  return 'auto';
}

const bundles: Record<'en' | 'fr', FluentBundle> = {
  en: (() => {
    const b = new FluentBundle('en', { useIsolating: false });
    b.addResource(new FluentResource(en));
    return b;
  })(),
  fr: (() => {
    const b = new FluentBundle('fr', { useIsolating: false });
    b.addResource(new FluentResource(fr));
    return b;
  })(),
};

let localeMode = $state<LocaleMode>(readStoredMode());

function syncDocumentLang(): void {
  if (typeof document !== 'undefined') {
    document.documentElement.lang = currentLang();
  }
}

syncDocumentLang();

export function getLocaleMode(): LocaleMode {
  return localeMode;
}

export function setLocaleMode(mode: LocaleMode): void {
  localeMode = mode;
  syncDocumentLang();
  try {
    localStorage.setItem(STORAGE_KEY, mode);
  } catch {
    // Ignore storage errors.
  }
}

export function currentLang(): 'en' | 'fr' {
  return localeMode === 'auto' ? detectLocale() : localeMode;
}

export function t(id: string, args?: Record<string, FluentVariable>): string {
  const bundle = bundles[currentLang()];
  const message = bundle.getMessage(id);
  return message?.value ? bundle.formatPattern(message.value, args) : id;
}

export function trackName(label: string): string {
  const id = `track-${label.replaceAll(' ', '-')}`;
  const bundle = bundles[currentLang()];
  return bundle.hasMessage(id) ? t(id) : label;
}
