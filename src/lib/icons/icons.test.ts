import { expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";

const folder = new URL(".", import.meta.url).pathname;
const drawn = readdirSync(folder).filter((file) => file.endsWith(".svg")).map((file) => file.slice(0, -4)).sort();
const known = [...readFileSync(`${folder}index.ts`, "utf8").matchAll(/^ {2}.*\| "[a-z]+".*$/gm)]
  .flatMap(([line]) => [...line.matchAll(/"([a-z]+)"/g)].map(([, name]) => name))
  .sort();

test("every icon the pages can name is drawn, and the other way around", () => {
  expect(drawn).toEqual(known);
});

test("icons are flat shapes in the color of the text around them", () => {
  for (const name of drawn) {
    const svg = readFileSync(`${folder}${name}.svg`, "utf8");
    expect(svg.includes('viewBox="0 0 24 24" fill="currentColor"')).toBe(true);
    expect(/stroke|<style|<script|gradient|filter|href|id=/i.test(svg)).toBe(false);
  }
});
