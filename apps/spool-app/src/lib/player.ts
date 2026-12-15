// Player timeline and transport math (EDT-12), kept pure so it can be tested
// without a video element.

import { clock } from '../format';

/** One frame at `fps` (from the clip's sidecar), 1/60 s when unknown. */
export function frameDuration(fps?: number): number {
  return fps && fps > 0 ? 1 / fps : 1 / 60;
}

/** The frame `dir` frames from `sec`, snapped to the frame grid, within `[0, max]`. */
export function stepFrame(sec: number, dir: 1 | -1, fps: number | undefined, max: number): number {
  const frame = frameDuration(fps);
  return clamp((Math.round(sec / frame) + dir) * frame, 0, max);
}

/** An In handle never passes Out, an Out handle never passes In, both stay within `[0, max]`. */
export function clampTrim(which: 'in' | 'out', sec: number, start: number, end: number, max: number): number {
  return which === 'in' ? clamp(sec, 0, Math.min(end, max)) : clamp(sec, Math.max(start, 0), max);
}

/** The time under a pointer at `x` on a timeline starting at `left`, `width` pixels wide. */
export function pointerToSec(x: number, left: number, width: number, max: number): number {
  return width > 0 ? clamp(((x - left) / width) * max, 0, max) : 0;
}

/**
 * NLE shuttle: the next signed rate after pressing `J` (back) or `L` (forward)
 * at `rate` (negative: playing in reverse, 0: paused). Each press in the same
 * direction doubles up to 4×; a press in the other direction slows down first,
 * through 1×, then turns around.
 */
export function nextShuttle(rate: number, key: 'J' | 'L'): number {
  const dir = key === 'L' ? 1 : -1;
  const along = rate * dir; // > 0 when already moving in the key's direction
  if (along <= 0 && Math.abs(rate) > 1) return -dir * Math.max(1, largestBelow(Math.abs(rate)));
  if (along <= 0) return dir;
  return dir * Math.min(4, smallestAbove(along));
}

const STEPS = [1, 2, 4];

function largestBelow(abs: number): number {
  return [...STEPS].reverse().find((s) => s < abs) ?? 1;
}

function smallestAbove(abs: number): number {
  return STEPS.find((s) => s > abs) ?? 4;
}

/** A volume read back from storage: within `[0, 1]`, full when missing or invalid. */
export function parseVolume(raw: string | null): number {
  const v = raw === null || raw === '' ? NaN : Number(raw);
  return Number.isFinite(v) ? clamp(v, 0, 1) : 1;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v));
}

/** `sec` as a clock with hundredths, for frame-level trim marks: `0:07.25`. */
export function timecode(sec: number): string {
  const cs = Math.floor(Math.max(0, sec) * 100 + 1e-6);
  return `${clock(Math.floor(cs / 100) * 1000)}.${String(cs % 100).padStart(2, '0')}`;
}
