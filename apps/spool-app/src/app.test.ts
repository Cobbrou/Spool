import { readFileSync } from 'node:fs';
import { FluentResource } from '@fluent/bundle';
import { expect, test } from 'vitest';
import { clock } from './format';

test('clock', () => {
  expect(clock(0)).toBe('0:00');
  expect(clock(7_650)).toBe('0:07');
  expect(clock(750_000)).toBe('12:30');
  expect(clock(3_723_000)).toBe('1:02:03');
});

test('every locale has every message', () => {
  const ids = (lang: string) =>
    new FluentResource(readFileSync(new URL(`../../../locales/${lang}/app.ftl`, import.meta.url), 'utf8')).body
      .map((entry) => entry.id)
      .sort();
  expect(ids('en').length).toBeGreaterThan(0);
  expect(ids('fr')).toEqual(ids('en'));
});
