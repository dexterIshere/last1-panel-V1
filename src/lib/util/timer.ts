// Repeating reads (GPU values, shader progress, new clips). They only run while
// someone can see them: nothing when the window is hidden or the page closed,
// and slower, or nothing, behind a game (window shown but not the active one).

export interface Pace {
  /** Delay between two reads while the window is active, in ms. */
  active: number;
  /** Same behind another window (a game). 0: none until the window is back. */
  behind: number;
}

/** What the timer needs from the browser (replaced in the tests). */
export interface Surroundings {
  hidden(): boolean;
  focused(): boolean;
  /** Calls back when one of them may have changed. Returns how to stop. */
  watch(changed: () => void): () => void;
  setTimeout(run: () => void, delay: number): unknown;
  clearTimeout(id: unknown): void;
}

const EVENTS = ["focus", "blur"] as const;

const browser: Surroundings = {
  hidden: () => document.hidden,
  focused: () => document.hasFocus(),
  watch(changed) {
    document.addEventListener("visibilitychange", changed);
    for (const name of EVENTS) window.addEventListener(name, changed);
    return () => {
      document.removeEventListener("visibilitychange", changed);
      for (const name of EVENTS) window.removeEventListener(name, changed);
    };
  },
  setTimeout: (run, delay) => setTimeout(run, delay),
  clearTimeout: (id) => clearTimeout(id as ReturnType<typeof setTimeout>),
};

/** Reads now, then at that pace. One read at a time: a slow one delays the next.
 * Returns how to stop, to give back to onMount or $effect. */
export function repeat(read: () => unknown, pace: Pace | (() => Pace), around: Surroundings = browser): () => void {
  let timer: unknown = null;
  let reading = false;
  let stopped = false;

  const delay = (): number => {
    const { active, behind } = typeof pace === "function" ? pace() : pace;
    return around.hidden() ? 0 : around.focused() ? active : behind;
  };

  function plan() {
    if (timer !== null) around.clearTimeout(timer);
    timer = null;
    const wait = delay();
    if (stopped || reading || wait <= 0) return;
    timer = around.setTimeout(() => {
      timer = null;
      void run();
    }, wait);
  }

  async function run() {
    if (stopped || reading) return;
    reading = true;
    try {
      await read();
    } finally {
      reading = false;
      plan();
    }
  }

  /** Back on screen: the values shown are old, read again right away. */
  function changed() {
    if (stopped || reading) return;
    if (delay() > 0 && timer === null) void run();
    else plan();
  }

  const unwatch = around.watch(changed);
  void run();
  return () => {
    stopped = true;
    unwatch();
    plan();
  };
}
