// Pure helpers of the library's power views (LIB-13): day groups, range
// selection, grid keyboard navigation and file sizes.
import type { Item } from '../types';
import { createdAtMs } from './filter';

export type DayGroup = {
  /// Local midnight of the day, in ms.
  day: number;
  items: Item[];
};

/** Local midnight of the day holding `ms`. */
export function dayStart(ms: number): number {
  const date = new Date(ms);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

/** Splits `items`, kept in their order, into runs saved the same local day. */
export function groupByDay(items: Item[]): DayGroup[] {
  const groups: DayGroup[] = [];
  for (const item of items) {
    const day = dayStart(createdAtMs(item));
    const last = groups.at(-1);
    if (last?.day === day) last.items.push(item);
    else groups.push({ day, items: [item] });
  }
  return groups;
}

/** The IDs from `anchorId` to `targetId` in `items`' order, both included;
 * only the target when the anchor is not among them. */
export function rangeIds(items: Item[], anchorId: string | null, targetId: string): string[] {
  const to = items.findIndex((i) => i.id === targetId);
  if (to < 0) return [];
  const from = anchorId === null ? -1 : items.findIndex((i) => i.id === anchorId);
  if (from < 0) return [targetId];
  const [start, end] = from <= to ? [from, to] : [to, from];
  return items.slice(start, end + 1).map((i) => i.id);
}

export type Box = { left: number; top: number; width: number; height: number };
export type Direction = 'left' | 'right' | 'up' | 'down';

/** The index of the box to move to from `from` with an arrow key, in a grid
 * laid out by the browser (rows that wrap, day headers between them): left
 * and right go to the previous and next item, up and down to the nearest
 * box, by horizontal center, on the closest row above or below. `from` when
 * there is none. */
export function moveInGrid(boxes: Box[], from: number, direction: Direction): number {
  if (direction === 'left') return Math.max(0, from - 1);
  if (direction === 'right') return Math.min(boxes.length - 1, from + 1);
  const origin = boxes[from];
  if (!origin) return from;
  const center = (b: Box) => b.left + b.width / 2;
  const below = direction === 'down';
  let rowTop: number | null = null;
  let best = from;
  let bestDistance = Infinity;
  for (let i = 0; i < boxes.length; i++) {
    const box = boxes[i];
    // Half a row of slack: boxes of one row may differ by a pixel.
    const beyond = below ? box.top > origin.top + origin.height / 2 : box.top < origin.top - origin.height / 2;
    if (!beyond) continue;
    const closer = rowTop === null || (below ? box.top < rowTop - 1 : box.top > rowTop + 1);
    const sameRow = rowTop !== null && Math.abs(box.top - rowTop) <= 1;
    if (closer) {
      rowTop = box.top;
      bestDistance = Infinity;
    } else if (!sameRow) {
      continue;
    }
    const distance = Math.abs(center(box) - center(origin));
    if (distance < bestDistance) {
      bestDistance = distance;
      best = i;
    }
  }
  return best;
}

/** `bytes` in the largest unit that keeps a whole part, in the user's
 * language: `3.4 GB`, `3,4 Go`. */
export function formatBytes(bytes: number, lang: string): string {
  const units = ['byte', 'kilobyte', 'megabyte', 'gigabyte', 'terabyte'] as const;
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return new Intl.NumberFormat(lang, {
    style: 'unit',
    unit: units[unit],
    unitDisplay: 'short',
    maximumFractionDigits: value < 10 && unit > 0 ? 1 : 0,
  }).format(value);
}
