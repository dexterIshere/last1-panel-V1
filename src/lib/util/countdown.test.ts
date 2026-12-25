import { expect, test } from "bun:test";
import { countdown, type Clock } from "./countdown";

function clock() {
  let tick: (() => void) | null = null;
  const real: Clock = {
    setInterval: (run) => (tick = run),
    clearInterval: () => (tick = null),
  };
  return { real, seconds: (n: number) => Array.from({ length: n }).forEach(() => tick?.()), running: () => tick !== null };
}

test("no answer: the old settings come back at the end, once", () => {
  const c = clock();
  const seen: number[] = [];
  const answers: boolean[] = [];
  countdown(3, (left) => seen.push(left), (keep) => answers.push(keep), c.real);
  c.seconds(2);
  expect(answers).toEqual([]);
  c.seconds(5);
  expect(seen).toEqual([2, 1, 0]);
  expect(answers).toEqual([false]);
  expect(c.running()).toBe(false);
});

test("kept: nothing comes back later", () => {
  const c = clock();
  const answers: boolean[] = [];
  const timer = countdown(5, () => undefined, (keep) => answers.push(keep), c.real);
  c.seconds(1);
  timer.answer(true);
  timer.answer(false);
  c.seconds(10);
  expect(answers).toEqual([true]);
});

test("page closed: no timer left", () => {
  const c = clock();
  const answers: boolean[] = [];
  countdown(5, () => undefined, (keep) => answers.push(keep), c.real).stop();
  expect(c.running()).toBe(false);
  expect(answers).toEqual([]);
});
