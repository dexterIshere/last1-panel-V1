<!-- A clip: a frame of it, its game, when. A click watches it, the rest is in "…",
     on a right click, or with the Delete key. -->
<script lang="ts">
  import type { Clip } from "$lib/api/types";
  import { gameOfClip } from "$lib/clips";
  import Icon from "$lib/components/ui/Icon.svelte";
  import Menu from "$lib/components/ui/Menu.svelte";
  import { locale, num, t } from "$lib/i18n.svelte";
  import { clipKey, onscreen, pictures } from "$lib/state/pictures.svelte";

  let {
    clip,
    onwatch,
    onfolder,
    ondelete,
  }: { clip: Clip; onwatch: () => void; onfolder: () => void; ondelete: () => void } = $props();

  let menu: Menu;

  const name = $derived(gameOfClip(clip.name) || t("Clip", "Clip"));
  const picture = $derived(pictures.get(clipKey(clip.path)));
  const size = $derived(
    clip.size >= 1e9 ? `${num(clip.size / 1e9, 1)} ${t("Go", "GB")}` : `${num(Math.max(1, Math.round(clip.size / 1e6)))} ${t("Mo", "MB")}`,
  );

  /** "Today, 21:30", "Yesterday, 21:30", "20 Oct, 21:30". */
  const when = $derived.by(() => {
    const date = new Date(clip.modified * 1000);
    const day = new Date(date).setHours(0, 0, 0, 0);
    const days = Math.round((new Date().setHours(0, 0, 0, 0) - day) / 86_400_000);
    const time = date.toLocaleTimeString(locale(), { hour: "2-digit", minute: "2-digit" });
    if (days === 0) return t(`Aujourd'hui, ${time}`, `Today, ${time}`);
    if (days === 1) return t(`Hier, ${time}`, `Yesterday, ${time}`);
    return `${date.toLocaleDateString(locale(), { day: "numeric", month: "short", year: days > 300 ? "numeric" : undefined })}, ${time}`;
  });
</script>

<li
  class="clip"
  oncontextmenu={(e) => {
    e.preventDefault();
    void menu.openAt(e.clientX, e.clientY);
  }}
>
  <button
    class="tile watch"
    data-tile
    onclick={onwatch}
    onkeydown={(e) => e.key === "Delete" && ondelete()}
    aria-label={t(`Voir ${name}, ${when}`, `Watch ${name}, ${when}`)}
  >
    <span class="frame" use:onscreen={() => pictures.askClip(clip.path)}>
      {#if picture}<img src={picture} alt="" draggable="false" />{/if}
      <span class="play" class:play--idle={picture}><Icon name="lecture" size={28} /></span>
    </span>
    <span class="text">
      <strong>{name}</strong>
      <span>{when} · {size}</span>
    </span>
  </button>
  <div class="more">
    <Menu
      bind:this={menu}
      label={t(`Autres actions : ${name}`, `More actions: ${name}`)}
      actions={[
        { label: t("Voir la vidéo", "Watch the video"), icon: "lecture", run: onwatch },
        { label: t("Ouvrir le dossier", "Open the folder"), icon: "dossier", run: onfolder },
        { label: t("Supprimer", "Delete"), icon: "poubelle", danger: true, run: ondelete },
      ]}
    />
  </div>
</li>

<style>
  .clip {
    position: relative;
  }

  .watch {
    display: grid;
    width: 100%;
  }

  .frame {
    position: relative;
    display: block;
    aspect-ratio: 16 / 9;
    overflow: hidden;
    background: var(--color-surface-raised);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }

  .play {
    position: absolute;
    top: 50%;
    left: 50%;
    display: grid;
    place-items: center;
    width: 3.5rem;
    height: 3.5rem;
    background: var(--color-bg);
    color: var(--color-heading);
    transform: translate(-50%, -50%);
    transition: opacity var(--duration-fast) var(--ease-out);
  }

  .play--idle {
    opacity: 0;
  }

  .watch:hover .play,
  .watch:focus-visible .play {
    opacity: 1;
  }

  .text {
    display: grid;
    padding: 0.75rem 3rem 0.875rem 1rem;
    color: var(--color-text-muted);
    font-size: var(--text-sm);
  }

  .text strong {
    overflow: hidden;
    color: var(--color-heading);
    font-size: 0.9375rem;
    font-weight: 600;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .more {
    position: absolute;
    right: 0.375rem;
    bottom: 0.75rem;
  }
</style>
