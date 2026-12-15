import { expect, test } from 'vitest';
import type { Item } from '../types';
import { countGames } from './filter';
import { type Box, dayStart, formatBytes, groupByDay, moveInGrid, rangeIds } from './library';

function item(id: string, created_at: string, size_bytes = 0): Item {
  return {
    path: `C:\\Clips\\${id}.mp4`,
    thumbnail: null,
    size_bytes,
    id,
    created_at,
    game: { name: 'Valorant' },
    duration_ms: 1000,
    video: { codec: 'h264', width: 1920, height: 1080, fps: 60 },
    audio_tracks: [],
    tags: [],
    favorite: false,
  };
}

// Local times: the groups follow the user's days, not UTC's.
const at = (d: number, h: number) => new Date(2026, 11, d, h).toISOString();

test('groupByDay keeps the order and splits on local days', () => {
  const items = [item('a', at(15, 23)), item('b', at(15, 1)), item('c', at(14, 22)), item('d', at(15, 9))];
  const groups = groupByDay(items);
  expect(groups.map((g) => g.items.map((i) => i.id))).toEqual([['a', 'b'], ['c'], ['d']]);
  expect(groups[0].day).toBe(dayStart(new Date(2026, 11, 15, 12).getTime()));
});

test('rangeIds selects between the anchor and the target, either way', () => {
  const items = ['a', 'b', 'c', 'd'].map((id) => item(id, at(15, 1)));
  expect(rangeIds(items, 'b', 'd')).toEqual(['b', 'c', 'd']);
  expect(rangeIds(items, 'd', 'b')).toEqual(['b', 'c', 'd']);
  expect(rangeIds(items, null, 'c')).toEqual(['c']);
  expect(rangeIds(items, 'gone', 'c')).toEqual(['c']);
  expect(rangeIds(items, 'a', 'gone')).toEqual([]);
});

test('moveInGrid follows the rows the browser laid out', () => {
  // Row 1: 3 cards; a day header; row 2: 2 cards; row 3: 1 card.
  const box = (left: number, top: number): Box => ({ left, top, width: 100, height: 80 });
  const boxes = [box(0, 0), box(110, 0), box(220, 0), box(0, 130), box(110, 131), box(0, 220)];
  expect(moveInGrid(boxes, 1, 'left')).toBe(0);
  expect(moveInGrid(boxes, 0, 'left')).toBe(0);
  expect(moveInGrid(boxes, 2, 'right')).toBe(3);
  expect(moveInGrid(boxes, 5, 'right')).toBe(5);
  expect(moveInGrid(boxes, 1, 'down')).toBe(4);
  expect(moveInGrid(boxes, 2, 'down')).toBe(4, 'the nearest card of a shorter row');
  expect(moveInGrid(boxes, 4, 'down')).toBe(5);
  expect(moveInGrid(boxes, 4, 'up')).toBe(1);
  expect(moveInGrid(boxes, 0, 'up')).toBe(0);
  expect(moveInGrid(boxes, 5, 'down')).toBe(5);
});

test('formatBytes picks the unit and the language', () => {
  expect(formatBytes(0, 'en')).toBe('0 byte');
  expect(formatBytes(3_400_000_000, 'en')).toBe('3.4 GB');
  expect(formatBytes(3_400_000_000, 'fr')).toMatch(/^3,4\s?Go$/);
  expect(formatBytes(512_000_000, 'en')).toBe('512 MB');
});

test('countGames sums the file sizes', () => {
  const items = [item('a', at(15, 1), 100), item('b', at(15, 2), 50)];
  expect(countGames(items)).toEqual([{ name: 'Valorant', count: 2, bytes: 150 }]);
});
