import { readFileSync } from 'node:fs';
import { FluentBundle, FluentResource } from '@fluent/bundle';
import { expect, test } from 'vitest';
import { clock } from './format';
import { countGames, countTags, filterAndSort } from './lib/filter';
import { formatHotkeyEvent } from './lib/hotkey';
import { backendId, customRuleIndices, uploadOf, withoutBackend, withUpload } from './lib/storage';
import { typeahead } from './lib/typeahead';
import type { Item, SyncRule } from './types';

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

test('counts use plural forms in both languages', () => {
  const format = (lang: string, count: number) => {
    const bundle = new FluentBundle(lang, { useIsolating: false });
    bundle.addResource(
      new FluentResource(readFileSync(new URL(`../../../locales/${lang}/app.ftl`, import.meta.url), 'utf8')),
    );
    const message = bundle.getMessage('library-count');
    return message?.value ? bundle.formatPattern(message.value, { count }) : '';
  };
  expect(format('en', 1)).toBe('1 item');
  expect(format('en', 2)).toBe('2 items');
  expect(format('fr', 1)).toBe('1 élément');
  expect(format('fr', 2)).toBe('2 éléments');
});

test('typeahead finds, refines and cycles like a native select', () => {
  const labels = ['Newest first', 'Oldest first', 'Longest first', 'Shortest first', 'Game (A–Z)'];
  expect(typeahead(labels, 's', 0)).toBe(3);
  expect(typeahead(labels, 'lo', 0)).toBe(2);
  expect(typeahead(labels, 'o', 0)).toBe(1);
  // A repeated letter moves to the next match, wrapping around.
  expect(typeahead(['Low', 'Medium', 'Long'], 'll', 0)).toBe(2);
  expect(typeahead(['Low', 'Medium', 'Long'], 'l', 2)).toBe(0);
  expect(typeahead(labels, 'x', 0)).toBe(-1);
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
      title: 'Wallbang',
      notes: 'From mid doors',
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
  // LIB-12: titles and notes are searched too.
  for (const search of ['WALLBANG', 'mid doors']) {
    expect(
      filterAndSort(items, { kind: 'all', favoritesOnly: false, game: null, tag: null, search, sort: 'newest' }).map(
        (i) => i.id,
      ),
    ).toEqual(['3']);
  }
});

test('countGames and countTags aggregate case-insensitively', () => {
  const items: Item[] = [
    makeItem({ id: '1', game: { name: 'Valorant' }, tags: ['Ace', 'clutch'] }),
    makeItem({ id: '2', game: { name: 'valorant' }, tags: ['ace'] }),
    makeItem({ id: '3', game: { name: 'Apex Legends' }, tags: ['win'] }),
  ];

  expect(countGames(items)).toEqual([
    { name: 'Valorant', count: 2, bytes: 0 },
    { name: 'Apex Legends', count: 1, bytes: 0 },
  ]);
  expect(countTags(items)).toEqual([
    { name: 'Ace', count: 2 },
    { name: 'clutch', count: 1 },
    { name: 'win', count: 1 },
  ]);
});

test('filterAndSort and facet counts stay fast with 5,000 clips (Phase 2 exit criterion)', () => {
  const games = ['Valorant', 'Counter-Strike 2', 'Elden Ring', 'Hades II', 'Apex Legends'];
  const tags = ['clutch', 'ace', 'funny', 'boss', 'win'];
  const items: Item[] = Array.from({ length: 5000 }, (_, i) =>
    makeItem({
      id: `clip-${String(i).padStart(5, '0')}`,
      game: { name: games[i % games.length] },
      duration_ms: 10_000 + (i % 120) * 1000,
      created_at: new Date(1_734_000_000_000 + i * 60_000).toISOString(),
      favorite: i % 10 === 0,
      tags: [tags[i % tags.length], tags[(i + 2) % tags.length]],
    }),
  );

  const start = performance.now();
  const filtered = filterAndSort(items, {
    kind: 'clip',
    favoritesOnly: false,
    game: 'Valorant',
    tag: 'clutch',
    search: 'val',
    sort: 'newest',
  });
  const gameCounts = countGames(items);
  const tagCounts = countTags(items);
  const elapsedMs = performance.now() - start;

  expect(filtered.length).toBeGreaterThan(0);
  expect(gameCounts).toHaveLength(5);
  expect(tagCounts).toHaveLength(5);
  expect(elapsedMs).toBeLessThan(250);
});

test('formatHotkeyEvent formats key combinations for global_hotkey', () => {
  expect(
    formatHotkeyEvent({ key: 'F10', code: 'F10', ctrlKey: false, altKey: true, shiftKey: false, metaKey: false }),
  ).toBe('Alt+F10');
  expect(
    formatHotkeyEvent({ key: 's', code: 'KeyS', ctrlKey: true, altKey: false, shiftKey: true, metaKey: false }),
  ).toBe('Ctrl+Shift+S');
  // AZERTY unshifted Digit1 produces "&" as key, should still map to "1".
  expect(
    formatHotkeyEvent({ key: '&', code: 'Digit1', ctrlKey: false, altKey: true, shiftKey: false, metaKey: false }),
  ).toBe('Alt+1');
  // Lone modifier press is ignored.
  expect(
    formatHotkeyEvent({ key: 'Control', code: 'ControlLeft', ctrlKey: true, altKey: false, shiftKey: false, metaKey: false }),
  ).toBeNull();
});

test('the upload menu edits its own rules and leaves the others alone', () => {
  const custom: SyncRule = { name: 'ranked', enabled: true, when: { game: 'Valorant' }, upload_to: ['r2'] };
  let rules: SyncRule[] = [custom];
  expect(uploadOf(rules, 'r2')).toBe('off');

  rules = withUpload(rules, 'r2', 'R2', 'all');
  expect(uploadOf(rules, 'r2')).toBe('all');
  rules = withUpload(rules, 'r2', 'R2', 'favorites');
  expect(uploadOf(rules, 'r2')).toBe('favorites');
  expect(rules).toHaveLength(2);
  expect(rules[0]).toBe(custom);
  rules = withUpload(rules, 'r2', 'R2', 'off');
  expect(rules).toEqual([custom]);

  const shared: SyncRule = { name: 'both', enabled: true, when: {}, upload_to: ['r2', 'gdrive'] };
  expect(withoutBackend([custom, shared], 'r2')).toEqual([{ ...shared, upload_to: ['gdrive'] }]);
  expect(customRuleIndices([custom, shared], ['r2', 'gdrive'])).toEqual([0, 1]);

  const simpleSingle: SyncRule = { name: 'R2', enabled: true, when: { favorite: true }, upload_to: ['r2'] };
  expect(customRuleIndices([simpleSingle, shared, custom], ['r2', 'gdrive'])).toEqual([1, 2]);
});

test('backend IDs are slugs, unique among the others', () => {
  expect(backendId('Mon NAS à la maison', 'sftp', [])).toBe('mon-nas-a-la-maison');
  expect(backendId('Google Drive', 'gdrive', ['google-drive'])).toBe('google-drive-2');
  expect(backendId('!!!', 'local', ['local'])).toBe('local-2');
});
