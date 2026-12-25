import { expect, test } from "bun:test";
import { next } from "./arrows";

// 3 columns, 7 tiles
const grid = Array.from({ length: 7 }, (_, i) => ({ x: (i % 3) * 110, y: Math.floor(i / 3) * 160, width: 100, height: 150 }));

test("left and right follow the reading order", () => {
  expect(next(grid, 2, "ArrowRight")).toBe(3);
  expect(next(grid, 3, "ArrowLeft")).toBe(2);
  expect(next(grid, 0, "ArrowLeft")).toBe(-1);
  expect(next(grid, 6, "ArrowRight")).toBe(-1);
});

test("up and down keep the column, or take the nearest", () => {
  expect(next(grid, 1, "ArrowDown")).toBe(4);
  expect(next(grid, 4, "ArrowUp")).toBe(1);
  expect(next(grid, 5, "ArrowDown")).toBe(6);
  expect(next(grid, 6, "ArrowDown")).toBe(-1);
  expect(next(grid, 0, "ArrowUp")).toBe(-1);
});
