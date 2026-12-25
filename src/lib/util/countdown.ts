// "Keep these settings?": without an answer before the end, the old settings come
// back by themselves. Kept out of the dialog so the tests can run it without waiting.

export interface Clock {
  setInterval(run: () => void, delay: number): unknown;
  clearInterval(id: unknown): void;
}

const real: Clock = {
  setInterval: (run, delay) => setInterval(run, delay),
  clearInterval: (id) => clearInterval(id as ReturnType<typeof setInterval>),
};

export interface Countdown {
  /** The player answered. Only the first answer counts. */
  answer(keep: boolean): void;
  /** The dialog goes away without an answer (page closed): no more timer. */
  stop(): void;
}

export function countdown(
  seconds: number,
  ontick: (left: number) => void,
  onanswer: (keep: boolean) => void,
  clock: Clock = real,
): Countdown {
  let left = seconds;
  let done = false;

  const stop = () => clock.clearInterval(timer);
  const answer = (keep: boolean) => {
    if (done) return;
    done = true;
    stop();
    onanswer(keep);
  };
  const timer = clock.setInterval(() => {
    left -= 1;
    ontick(Math.max(0, left));
    if (left <= 0) answer(false);
  }, 1000);
  return { answer, stop };
}
