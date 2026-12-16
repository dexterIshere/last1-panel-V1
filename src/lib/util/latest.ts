// Only sends the latest value. While a slider moves, in-between values get
// batched (`delay`) and only one send runs at a time. The last value always goes out.

export interface Latest<T> {
  push(value: T): void;
  /** Sends right now (slider released, button). */
  flush(): Promise<void>;
  readonly busy: boolean;
}

export function latest<T>(send: (value: T) => Promise<void>, delay: number, onError: (error: unknown) => void): Latest<T> {
  let pending: { value: T } | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running: Promise<void> | null = null;

  async function drain(): Promise<void> {
    while (pending) {
      const { value } = pending;
      pending = null;
      try {
        await send(value);
      } catch (error) {
        onError(error);
      }
    }
  }

  function start(): Promise<void> {
    clearTimeout(timer);
    if (!running) {
      running = drain().finally(() => (running = null));
    }
    return running;
  }

  return {
    push(value: T) {
      pending = { value };
      clearTimeout(timer);
      timer = setTimeout(start, delay);
    },
    async flush() {
      await start();
      // a value came in while sending, send it next
      if (pending) await start();
    },
    get busy() {
      return running !== null;
    },
  };
}
