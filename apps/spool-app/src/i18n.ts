// The window's strings, from locales/ (Fluent), in the user's language.
import { FluentBundle, FluentResource, type FluentVariable } from '@fluent/bundle';
import en from '../../../locales/en/app.ftl?raw';
import fr from '../../../locales/fr/app.ftl?raw';

export const SOURCES: Record<string, string> = { en, fr };

/// The webview's language if Spool has it, English otherwise.
export const lang = navigator.language.split('-')[0] in SOURCES ? navigator.language.split('-')[0] : 'en';

const bundle = new FluentBundle(lang, { useIsolating: false });
bundle.addResource(new FluentResource(SOURCES[lang]));

/// The message `id`, or `id` itself if it is missing.
export function t(id: string, args?: Record<string, FluentVariable>): string {
  const message = bundle.getMessage(id);
  return message?.value ? bundle.formatPattern(message.value, args) : id;
}

/// An audio track's name: spoold's label, translated when Spool knows it.
export function trackName(label: string): string {
  const id = `track-${label.replaceAll(' ', '-')}`;
  return bundle.hasMessage(id) ? t(id) : label;
}
