// Upload rules (STO-10) as the storage settings show them: per backend,
// every new clip, favorites only, or none.

import type { SyncRule } from '../types';

export type Upload = 'all' | 'favorites' | 'off';

/** A rule the per-backend quick upload menu manages: every clip, or favorites, to `id` alone. */
function simple(rule: SyncRule, id: string): boolean {
  const when = rule.when;
  return (
    rule.upload_to.length === 1 &&
    rule.upload_to[0] === id &&
    !when.game &&
    !when.tags?.length &&
    !when.kind &&
    when.favorite !== false
  );
}

/** True when `rule` is managed by a single backend's quick upload dropdown. */
export function isSimpleRule(rule: SyncRule, backendIds: string[]): boolean {
  return rule.upload_to.length === 1 && backendIds.includes(rule.upload_to[0]) && simple(rule, rule.upload_to[0]);
}

/** Returns indices of multi-destination or conditional rules not managed by a single backend dropdown (STO-12). */
export function customRuleIndices(rules: SyncRule[], backendIds: string[]): number[] {
  const out: number[] = [];
  for (let i = 0; i < rules.length; i++) {
    if (!isSimpleRule(rules[i], backendIds)) out.push(i);
  }
  return out;
}

export function uploadOf(rules: SyncRule[], id: string): Upload {
  const rule = rules.find((r) => r.enabled && simple(r, id));
  if (!rule) return 'off';
  return rule.when.favorite ? 'favorites' : 'all';
}

/** `rules` with the menu's rule for `id` set to `upload`; other rules kept. */
export function withUpload(rules: SyncRule[], id: string, name: string, upload: Upload): SyncRule[] {
  const kept = rules.filter((r) => !simple(r, id));
  if (upload === 'off') return kept;
  return [
    ...kept,
    {
      name,
      enabled: true,
      when: { favorite: upload === 'favorites' ? true : null, game: null, tags: [], kind: null },
      upload_to: [id],
    },
  ];
}

/** `rules` without backend `id`: a rule left with no target goes. */
export function withoutBackend(rules: SyncRule[], id: string): SyncRule[] {
  return rules
    .map((r) => ({ ...r, upload_to: r.upload_to.filter((target) => target !== id) }))
    .filter((r) => r.upload_to.length > 0);
}

/** `name` as an ID that config.toml and the keychain take, unique among `taken`. */
export function backendId(name: string, fallback: string, taken: string[]): string {
  const base =
    name
      .toLowerCase()
      .normalize('NFD')
      .replace(/[̀-ͯ]/g, '')
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '') || fallback;
  let id = base;
  for (let n = 2; taken.includes(id); n++) id = `${base}-${n}`;
  return id;
}
