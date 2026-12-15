import type { FilterKind, Item, SortOption } from '../types';

export type LibraryFilter = {
  kind: FilterKind;
  favoritesOnly: boolean;
  game: string | null;
  tag: string | null;
  search: string;
  sort: SortOption;
};

export type FacetCount = {
  name: string;
  count: number;
  /// Total size of the files, for games (LIB-13).
  bytes?: number;
};

const parsedCreatedAt = new WeakMap<Item, number>();

/** Returns `Date.parse(item.created_at)`, cached per item instance. */
export function createdAtMs(item: Item): number {
  let ms = parsedCreatedAt.get(item);
  if (ms === undefined) {
    ms = Date.parse(item.created_at);
    parsedCreatedAt.set(item, ms);
  }
  return ms;
}

export function itemKind(item: Item): 'clip' | 'screenshot' {
  return item.kind === 'screenshot' ? 'screenshot' : 'clip';
}

/** Filters and sorts library items in a single pass (LIB-05). */
export function filterAndSort(items: Item[], filter: LibraryFilter): Item[] {
  const needle = filter.search.trim().toLowerCase();
  const gameNeedle = filter.game?.toLowerCase() ?? null;
  const tagNeedle = filter.tag?.toLowerCase() ?? null;

  const filtered = items.filter((item) => {
    if (filter.kind !== 'all' && itemKind(item) !== filter.kind) return false;
    if (filter.favoritesOnly && !item.favorite) return false;
    if (gameNeedle && item.game.name.toLowerCase() !== gameNeedle) return false;
    if (tagNeedle && !(item.tags ?? []).some((tag) => tag.toLowerCase() === tagNeedle)) return false;
    if (needle) {
      const inGame = item.game.name.toLowerCase().includes(needle);
      const inTag = (item.tags ?? []).some((tag) => tag.toLowerCase().includes(needle));
      const inText = [item.title, item.notes].some((text) => text?.toLowerCase().includes(needle));
      if (!inGame && !inTag && !inText) return false;
    }
    return true;
  });

  const sorted = filtered.slice();
  switch (filter.sort) {
    case 'newest':
      sorted.sort((a, b) => createdAtMs(b) - createdAtMs(a));
      break;
    case 'oldest':
      sorted.sort((a, b) => createdAtMs(a) - createdAtMs(b));
      break;
    case 'longest':
      sorted.sort((a, b) => b.duration_ms - a.duration_ms || createdAtMs(b) - createdAtMs(a));
      break;
    case 'shortest':
      sorted.sort((a, b) => a.duration_ms - b.duration_ms || createdAtMs(b) - createdAtMs(a));
      break;
    case 'game':
      sorted.sort(
        (a, b) =>
          a.game.name.localeCompare(b.game.name, undefined, { sensitivity: 'base' }) ||
          createdAtMs(b) - createdAtMs(a),
      );
      break;
  }
  return sorted;
}

/** Aggregates unique game names with counts and file sizes, sorted by count desc then name. */
export function countGames(items: Item[]): FacetCount[] {
  const map = new Map<string, { name: string; count: number; bytes: number }>();
  for (const item of items) {
    const key = item.game.name.toLowerCase();
    const existing = map.get(key);
    if (existing) {
      existing.count += 1;
      existing.bytes += item.size_bytes ?? 0;
    } else {
      map.set(key, { name: item.game.name, count: 1, bytes: item.size_bytes ?? 0 });
    }
  }
  return Array.from(map.values()).sort(
    (a, b) => b.count - a.count || a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }),
  );
}

/** Aggregates unique tags with counts, sorted by count desc then name. */
export function countTags(items: Item[]): FacetCount[] {
  const map = new Map<string, { name: string; count: number }>();
  for (const item of items) {
    for (const tag of item.tags ?? []) {
      const key = tag.toLowerCase();
      const existing = map.get(key);
      if (existing) {
        existing.count += 1;
      } else {
        map.set(key, { name: tag, count: 1 });
      }
    }
  }
  return Array.from(map.values()).sort(
    (a, b) => b.count - a.count || a.name.localeCompare(b.name, undefined, { sensitivity: 'base' }),
  );
}
