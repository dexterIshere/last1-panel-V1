// Pictures already on this PC: Steam's covers and wide art, a frame of a clip. Read one
// at a time and only for what's on screen, kept while the window is open. Nothing found:
// null, and the tile has its own.

import { api } from "$lib/api/ipc";
import photo from "$lib/assets/scene.jpg?inline";
import { SvelteMap } from "svelte/reactivity";

type Read = () => Promise<string | null>;

class Pictures {
  /** undefined: not read yet. null: none on this PC. */
  private known = new SvelteMap<string, string | null>();
  private waiting = new Map<string, Read>();
  private reading = false;

  get(key: string): string | null | undefined {
    return this.known.get(key);
  }

  private ask(key: string, read: Read) {
    if (this.known.has(key) || this.waiting.has(key)) return;
    this.waiting.set(key, read);
    void this.next();
  }

  private async next() {
    if (this.reading) return;
    this.reading = true;
    for (const [key, read] of this.waiting) {
      const picture = await read().catch(() => null);
      this.known.set(key, picture?.startsWith("data:image/") ? picture : null);
      this.waiting.delete(key);
    }
    this.reading = false;
  }

  askCover(appId: number) {
    this.ask(coverKey(appId), () => api.gameCover(appId));
  }

  /** Wide art of a game, else of the last one played, else our photo. Undefined
   * while it's being read. */
  scene(appId: number | null = null): string | undefined {
    const own = appId === null ? null : this.known.get(sceneKey(appId));
    if (own !== null) return own;
    const last = this.known.get(sceneKey(null));
    return last === null ? photo : last;
  }

  askScene(appId: number | null = null) {
    if (appId !== null) this.ask(sceneKey(appId), () => api.gameScene(appId));
    this.ask(sceneKey(null), () => api.gameScene(null));
  }

  askClip(path: string) {
    this.ask(clipKey(path), () => api.clipPicture(path));
  }
}

export const coverKey = (appId: number) => `cover:${appId}`;
const sceneKey = (appId: number | null) => `scene:${appId ?? "last"}`;
export const clipKey = (path: string) => `clip:${path}`;

export const pictures = new Pictures();

/** Svelte action: calls `seen` once the element comes on screen (or close to it). */
export function onscreen(node: HTMLElement, seen: () => void) {
  const observer = new IntersectionObserver(
    (entries) => {
      if (!entries.some((entry) => entry.isIntersecting)) return;
      observer.disconnect();
      seen();
    },
    { rootMargin: "200px" },
  );
  observer.observe(node);
  return { destroy: () => observer.disconnect() };
}
