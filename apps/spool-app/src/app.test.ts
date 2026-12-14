import { readFileSync } from 'node:fs';
import { FluentResource } from '@fluent/bundle';
import { expect, test } from 'vitest';
import { clock } from './format';
import { countGames, countTags, filterAndSort } from './lib/filter';
import type { Item } from './types';

function makeItem(overrides: Partial<Item> & { id: string }): Item {
  return {
    path: `C:\\Clips\\${overrides.id}.mp4`,
    thumbnail: null,
    kind: 'clip',
    created_at: '2026-12-14T18:00:00Z',
    game: { name: 'Valorant' },
    duration_ms: 30_000,
    video: { codec: 'h264', width: 1920, height: 1080, fps: 60 },
    audio_tracks: [{ label: 'system audio' }],
    tags: [],
    favorite: false,
    ...overrides,
  };
}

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

test('filterAndSort filters by kind, favorites, game, tag, and search', () => {
  const items: Item[] = [
    makeItem({
      id: '1',
      game: { name: 'Counter-Strike 2' },
      duration_ms: 45_000,
      created_at: '2026-12-14T19:00:00Z',
      tags: ['ace', 'clutch'],
      favorite: true,
    }),
    makeItem({
      id: '2',
      kind: 'screenshot',
      game: { name: 'Hades II' },
      duration_ms: 0,
      created_at: '2026-12-14T20:00:00Z',
      tags: ['boss'],
    }),
    makeItem({
      id: '3',
      game: { name: 'Counter-Strike 2' },
      duration_ms: 15_000,
      created_at: '2026-12-14T17:00:00Z',
      tags: ['funny'],
    }),
  ];

  expect(
    filterAndSort(items, { kind: 'all', favoritesOnly: false, game: null, tag: null, search: '', sort: 'newest' }).map(
      (i) => i.id,
    ),
  ).toEqual(['2', '1', '3']);

  expect(
    filterAndSort(items, { kind: 'clip', favoritesOnly: false, game: null, tag: null, search: '', sort: 'longest' }).map(
      (i) => i.id,
    ),
  ).toEqual(['1', '3']);

  expect(
    filterAndSort(items, { kind: 'all', favoritesOnly: true, game: null, tag: null, search: '', sort: 'newest' }).map(
      (i) => i.id,
    ),
  ).toEqual(['1']);

  expect(
    filterAndSort(items, {
      kind: 'all',
      favoritesOnly: false,
      game: null,
      tag: 'clutch',
      search: '',
      sort: 'newest',
    }).map((i) => i.id),
  ).toEqual(['1']);

  expect(
    filterAndSort(items, {
      kind: 'all',
      favoritesOnly: false,
      game: null,
      tag: null,
      search: 'hades',
      sort: 'newest',
    }).map((i) => i.id),
  ).toEqual(['2']);
});

test('countGames and countTags aggregate case-insensitively', () => {
  const items: Item[] = [
    makeItem({ id: '1', game: { name: 'Valorant' }, tags: ['Ace', 'clutch'] }),
    makeItem({ id: '2', game: { name: 'valorant' }, tags: ['ace'] }),
    makeItem({ id: '3', game: { name: 'Apex Legends' }, tags: ['win'] }),
  ];

  expect(countGames(items)).toEqual([
    { name: 'Valorant', count: 2 },
    { name: 'Apex Legends', count: 1 },
  ]);
  expect(countTags(items)).toEqual([
    { name: 'Ace', count: 2 },
    { name: 'clutch', count: 1 },
    { name: 'win', count: 1 },
  ]);
});
