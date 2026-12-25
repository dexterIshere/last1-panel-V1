import { expect, test } from "bun:test";
import { confirmed } from "./confirm";

function page() {
  const deleted: string[] = [];
  const questions: (string | null)[] = [];
  return { deleted, questions, video: confirmed<string>((v) => questions.push(v), (v) => deleted.push(v)) };
}

test("clicking Delete deletes nothing: it asks", () => {
  const { deleted, questions, video } = page();
  video.ask("a.mp4");
  expect(questions).toEqual(["a.mp4"]);
  expect(deleted).toEqual([]);
});

test("no keeps the video, even with a late yes", () => {
  const { deleted, questions, video } = page();
  video.ask("a.mp4");
  video.no();
  video.yes();
  expect(questions).toEqual(["a.mp4", null, null]);
  expect(deleted).toEqual([]);
});

test("yes deletes that video, once", () => {
  const { deleted, video } = page();
  video.ask("a.mp4");
  video.yes();
  video.yes();
  expect(deleted).toEqual(["a.mp4"]);
});
