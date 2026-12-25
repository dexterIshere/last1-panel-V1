<script lang="ts">
  import Sidebar from "$lib/components/layout/Sidebar.svelte";
  import Callout from "$lib/components/ui/Callout.svelte";
  import Clips from "$lib/sections/Clips.svelte";
  import NewsBanner from "$lib/components/NewsBanner.svelte";
  import Colors from "$lib/sections/Colors.svelte";
  import Display from "$lib/sections/Display.svelte";
  import Games from "$lib/sections/Games.svelte";
  import Mouse from "$lib/sections/Mouse.svelte";
  import GpuTuning from "$lib/sections/Gpu.svelte";
  import Performance from "$lib/sections/Performance.svelte";
  import ShaderBanner from "$lib/components/ShaderBanner.svelte";
  import { i18n, t } from "$lib/i18n.svelte";
  import { app } from "$lib/state/app.svelte";
  import { isTauri } from "@tauri-apps/api/core";
  import { onMount } from "svelte";

  const PAGES = { games: Games, perf: Performance, clips: Clips, colors: Colors, display: Display, mouse: Mouse, gpu: GpuTuning };

  let ready = $state(false);
  let main: HTMLElement;
  const Page = $derived(PAGES[app.section]);

  $effect(() => {
    document.documentElement.lang = i18n.lang;
  });

  // another page starts from its top
  $effect(() => {
    void app.section;
    main.scrollTop = 0;
  });

  onMount(async () => {
    // outside Tauri, `vite dev` runs on a fake PC so the UI can be worked on
    // in a browser. Stripped from release builds
    if (import.meta.env.DEV && !isTauri()) {
      const { installMockBackend } = await import("$lib/dev/mock-backend");
      installMockBackend();
    }
    await app.init();
    ready = true;
  });
</script>

<div class="app">
  <Sidebar />
  <main bind:this={main}>
    <div class="page">
      {#if app.error}
        <Callout kind="danger" title={t("Last1 Panel n'a pas pu lire ce PC", "Last1 Panel couldn't read this PC")}>{app.error}</Callout>
      {/if}
      {#if ready}
        <NewsBanner />
        <ShaderBanner />
        <svelte:boundary>
          {#key app.section}<Page />{/key}
          {#snippet failed(error, reset)}
            <Callout kind="danger" title={t("Cette page n'a pas pu s'afficher", "This page couldn't be displayed")}>
              {error instanceof Error ? error.message : String(error)}
              {#snippet actions()}<button class="btn btn--primary" onclick={reset}>{t("Réessayer", "Try again")}</button>{/snippet}
            </Callout>
          {/snippet}
        </svelte:boundary>
      {/if}
    </div>
  </main>
</div>

<style>
  .app {
    display: flex;
    height: 100vh;
  }

  main {
    flex: 1;
    min-width: 0;
    /* always its room, or the page jumps sideways when it starts to scroll */
    overflow-y: scroll;
  }

  /* same margins and width as the go-to-linux window (go-to-linux.qml, Page) */
  .page {
    display: flex;
    flex-direction: column;
    gap: 1.5rem;
    max-width: 75rem;
    min-height: 100%;
    margin: 0 auto;
    padding: 2.5rem calc(2.5rem - var(--scrollbar)) 1.5rem 2.5rem;
  }
</style>
