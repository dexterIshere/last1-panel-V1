/** Something that can't be undone (deleting a video, a profile): `ask` only shows the
 * question, `run` waits for a yes, and one question runs it once at most. */
export function confirmed<T>(onquestion: (item: T | null) => void, run: (item: T) => unknown) {
  let waiting: { item: T } | null = null;
  const close = () => {
    const asked = waiting;
    waiting = null;
    onquestion(null);
    return asked;
  };
  return {
    ask(item: T) {
      waiting = { item };
      onquestion(item);
    },
    yes() {
      const asked = close();
      if (asked) void run(asked.item);
    },
    no: () => void close(),
  };
}
