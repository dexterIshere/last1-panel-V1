import { expect, test } from "bun:test";
import { repeat, type Surroundings } from "./timer";

/** A window and a clock the test moves itself. */
function window() {
  let hidden = false;
  let focused = true;
  let now = 0;
  let watchers: (() => void)[] = [];
  let timers: { at: number; run: () => void }[] = [];
  const around: Surroundings = {
    hidden: () => hidden,
    focused: () => focused,
    watch(changed) {
      watchers.push(changed);
      return () => (watchers = watchers.filter((w) => w !== changed));
    },
    setTimeout(run, delay) {
      const timer = { at: now + delay, run };
      timers.push(timer);
      return timer;
    },
    clearTimeout: (id) => (timers = timers.filter((timer) => timer !== id)),
  };
  return {
    around,
    show(state: { hidden?: boolean; focused?: boolean }) {
      hidden = state.hidden ?? hidden;
      focused = state.focused ?? focused;
      watchers.forEach((changed) => changed());
    },
    async pass(ms: number) {
      const end = now + ms;
      for (;;) {
        await Promise.resolve().then(() => undefined).then(() => undefined);
        const due = timers.filter((timer) => timer.at <= end).sort((a, b) => a.at - b.at)[0];
        if (!due) break;
        now = due.at;
        timers = timers.filter((timer) => timer !== due);
        due.run();
      }
      now = end;
    },
    pending: () => timers.length,
    watching: () => watchers.length,
  };
}

test("reads right away, then at its pace", async () => {
  const w = window();
  let reads = 0;
  repeat(() => reads++, { active: 1000, behind: 0 }, w.around);
  expect(reads).toBe(1);
  await w.pass(3000);
  expect(reads).toBe(4);
});

test("a hidden window has no timer left, and reads again once shown", async () => {
  const w = window();
  let reads = 0;
  repeat(() => reads++, { active: 1000, behind: 5000 }, w.around);
  await w.pass(1000);
  w.show({ hidden: true });
  expect(w.pending()).toBe(0);
  await w.pass(60_000);
  expect(reads).toBe(2);
  w.show({ hidden: false });
  expect(reads).toBe(3);
});

test("behind a game: slower, or nothing", async () => {
  const slow = window();
  let reads = 0;
  repeat(() => reads++, { active: 1000, behind: 5000 }, slow.around);
  await slow.pass(0);
  slow.show({ focused: false });
  await slow.pass(10_000);
  expect(reads).toBe(3);

  const none = window();
  let others = 0;
  repeat(() => others++, { active: 1000, behind: 0 }, none.around);
  await none.pass(0);
  none.show({ focused: false });
  expect(none.pending()).toBe(0);
  await none.pass(60_000);
  expect(others).toBe(1);
});

test("a closed page leaves nothing running", async () => {
  const w = window();
  let reads = 0;
  const stop = repeat(() => reads++, { active: 1000, behind: 1000 }, w.around);
  await w.pass(0);
  stop();
  expect(w.pending()).toBe(0);
  expect(w.watching()).toBe(0);
  await w.pass(10_000);
  expect(reads).toBe(1);
});

test("a slow read never overlaps the next one", async () => {
  const w = window();
  let running = 0;
  let most = 0;
  let end = () => {};
  repeat(
    () => {
      most = Math.max(most, ++running);
      return new Promise<void>((resolve) => (end = () => (running--, resolve())));
    },
    { active: 1000, behind: 0 },
    w.around,
  );
  await w.pass(5000);
  w.show({ focused: false });
  w.show({ focused: true });
  expect(most).toBe(1);
  end();
  await w.pass(1000);
  expect(most).toBe(1);
  expect(running).toBe(1);
});
