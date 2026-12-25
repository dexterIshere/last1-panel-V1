// The tests run on bun itself (`bun test src`): only what they use of it, so its
// types aren't one more dependency.
declare module "bun:test" {
  export function test(name: string, run: () => unknown): void;
  interface Expectation {
    toBeNull(): void;
    toBe(value: unknown): void;
    toEqual(value: unknown): void;
    toBeLessThanOrEqual(value: number): void;
  }
  export function expect(value: unknown): Expectation;
}

declare module "node:fs" {
  export function readdirSync(folder: string): string[];
  export function readFileSync(file: string, encoding: "utf8"): string;
}
