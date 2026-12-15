import { expect, test } from 'vitest';
import { clampTrim, frameDuration, nextShuttle, parseVolume, pointerToSec, stepFrame, timecode } from './player';

test('frame duration comes from the fps, 1/60 s when unknown', () => {
  expect(frameDuration(30)).toBeCloseTo(1 / 30);
  expect(frameDuration(undefined)).toBeCloseTo(1 / 60);
  expect(frameDuration(0)).toBeCloseTo(1 / 60);
});

test('frame steps snap to the frame grid and stay within the clip', () => {
  expect(stepFrame(1, 1, 30, 10)).toBeCloseTo(31 / 30);
  expect(stepFrame(1, -1, 30, 10)).toBeCloseTo(29 / 30);
  // Between two frames: one frame from the nearest one.
  expect(stepFrame(1.01, 1, 30, 10)).toBeCloseTo(31 / 30);
  expect(stepFrame(0, -1, 60, 10)).toBe(0);
  expect(stepFrame(10, 1, 60, 10)).toBe(10);
});

test('trim handles never cross each other or leave the clip', () => {
  expect(clampTrim('in', 4, 2, 8, 10)).toBe(4);
  expect(clampTrim('in', 9, 2, 8, 10)).toBe(8);
  expect(clampTrim('in', -1, 2, 8, 10)).toBe(0);
  expect(clampTrim('out', 1, 2, 8, 10)).toBe(2);
  expect(clampTrim('out', 12, 2, 8, 10)).toBe(10);
});

test('a pointer maps to a time on the timeline', () => {
  expect(pointerToSec(150, 100, 200, 20)).toBe(5);
  expect(pointerToSec(50, 100, 200, 20)).toBe(0);
  expect(pointerToSec(400, 100, 200, 20)).toBe(20);
  expect(pointerToSec(150, 100, 0, 20)).toBe(0);
});

test('J and L shuttle like an NLE', () => {
  const press = (rate: number, keys: string) =>
    [...keys].reduce((r, k) => nextShuttle(r, k as 'J' | 'L'), rate);
  expect(press(0, 'L')).toBe(1);
  expect(press(0, 'LL')).toBe(2);
  expect(press(0, 'LLLL')).toBe(4);
  expect(press(1.5, 'L')).toBe(2);
  expect(press(0.5, 'L')).toBe(1);
  // J slows a fast forward down, then turns around.
  expect(press(4, 'J')).toBe(2);
  expect(press(4, 'JJ')).toBe(1);
  expect(press(4, 'JJJ')).toBe(-1);
  expect(press(0, 'JJJ')).toBe(-4);
  expect(press(-4, 'L')).toBe(-2);
  expect(press(-1, 'L')).toBe(1);
});

test('a stored volume is read back within 0..1', () => {
  expect(parseVolume('0.4')).toBe(0.4);
  expect(parseVolume('3')).toBe(1);
  expect(parseVolume('-1')).toBe(0);
  expect(parseVolume(null)).toBe(1);
  expect(parseVolume('')).toBe(1);
  expect(parseVolume('loud')).toBe(1);
});

test('timecode shows hundredths', () => {
  expect(timecode(7.25)).toBe('0:07.25');
  expect(timecode(0)).toBe('0:00.00');
  expect(timecode(62.5)).toBe('1:02.50');
  expect(timecode(-1)).toBe('0:00.00');
});
