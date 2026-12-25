<!-- Keeps the settings on screen under a name, for the screen or for a game. -->
<script lang="ts">
  import type { Game } from "$lib/api/types";
  import Dialog from "$lib/components/ui/Dialog.svelte";
  import Select from "$lib/components/ui/Select.svelte";
  import { t } from "$lib/i18n.svelte";

  let { games, onsave, onclose }: { games: Game[]; onsave: (name: string, game: Game | null) => void; onclose: () => void } = $props();

  const id = $props.id();
  let name = $state("");
  let picked = $state("");
  const game = $derived(games.find((g) => String(g.appId) === picked) ?? null);
</script>

<Dialog title={t("Garder ces réglages", "Keep these settings")} icon="couleurs" {onclose}>
  <form
    id="{id}-form"
    onsubmit={(e) => {
      e.preventDefault();
      onsave(name.trim(), game);
    }}
  >
    <label>
      {t("Nom", "Name")}
      <input data-first type="text" maxlength="60" placeholder={game?.name ?? t("Soirée", "Evening")} bind:value={name} />
    </label>
    {#if games.length > 0}
      <div class="for">
        {t("Pour", "For")}
        <Select
          label={t("Pour", "For")}
          value={picked}
          options={[{ value: "", label: t("L'écran", "The screen") }, ...games.map((g) => ({ value: String(g.appId), label: g.name }))]}
          onchoose={(id) => (picked = id)}
        />
      </div>
    {/if}
  </form>
  {#snippet actions()}
    <button class="btn" onclick={onclose}>{t("Annuler", "Cancel")}</button>
    <button class="btn btn--primary" type="submit" form="{id}-form">{t("Garder", "Keep")}</button>
  {/snippet}
</Dialog>

<style>
  form {
    display: grid;
    gap: var(--space-4);
  }

  label,
  .for {
    display: grid;
    gap: var(--space-1);
    color: var(--color-heading);
    font-weight: 600;
  }
</style>
