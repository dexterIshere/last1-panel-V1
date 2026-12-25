// First letters typed in a list, to jump to an option.

/** Gives the option to go to from `from`, or -1. Letters typed close together make a word;
 * the same letter again goes on to the next option that starts with it. */
export function spell(now: () => number = Date.now, pause = 700) {
  let word = "";
  let last = -Infinity;
  const plain = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

  return (key: string, labels: string[], from: number): number => {
    const time = now();
    word = time - last < pause ? word + plain(key) : plain(key);
    last = time;
    const same = [...word].every((letter) => letter === word[0]);
    // a longer word may still be the option we're on
    const start = same ? from + 1 : Math.max(0, from);
    const find = same && !labels.some((label) => plain(label).startsWith(word)) ? word[0] : word;
    for (let i = 0; i < labels.length; i++) {
      const at = (start + i) % labels.length;
      if (plain(labels[at]).startsWith(find)) return at;
    }
    return -1;
  };
}
