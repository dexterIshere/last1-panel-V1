// Running fix on the Performance page. Kept when the player switches pages since
// a system update can take ages. Coming back picks it up instead of starting another.

import { api } from "$lib/api/ipc";
import type { PerfFix, PerfFixed } from "$lib/api/types";

class PerfFixState {
  /** Fixes in progress (one, or all of them). */
  kinds = $state<PerfFix[]>([]);
  running: Promise<PerfFixed> | null = null;

  start(kinds: PerfFix[]): Promise<PerfFixed> {
    if (this.running) return this.running;
    this.kinds = kinds;
    this.running = api.performanceFix(kinds).finally(() => {
      this.kinds = [];
      this.running = null;
    });
    return this.running;
  }
}

export const perfFix = new PerfFixState();
