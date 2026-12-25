<script lang="ts">
  import { app } from "../store.svelte";
  import Artwork from "./Artwork.svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  import type { Game } from "../types";
  let { game }: { game: Game } = $props();
  const t = app.t;
  let trust = $state(false);
</script>

<Dialog
  label={t(`Iniciar ${game.Title}`, `Start ${game.Title}`)}
  onclose={() => {
    if (app.launching === game) app.launching = null;
  }}
>
  <div class="cover"><Artwork id={game.Id} title={game.Title} landscape eager /></div>
  <div class="copy">
    <h2>{t(`Iniciar ${game.Title}`, `Start ${game.Title}`)}</h2>
    <p>
      {t(
        "El motor es experimental y ejecuta el programa con los permisos de tu cuenta. Inicia solo software local en el que confíes.",
        "The engine is experimental and runs the program with your account permissions. Only start local software you trust.",
      )}
    </p>
    <label>
      <input type="checkbox" bind:checked={trust} />
      {t("No volver a preguntar en este título", "Do not ask again for this title")}
    </label>
    <div class="actions">
      <button class="button ghost" onclick={() => (app.launching = null)}
        >{t("Cancelar", "Cancel")}</button
      >
      <button
        class="button primary"
        data-initial
        disabled={!app.canLaunch(game)}
        onclick={() => app.launch(game, trust)}
        ><Icon name="play" size={16} />{t("Iniciar", "Start")}</button
      >
    </div>
  </div>
</Dialog>

<style>
  .cover {
    mask-image: linear-gradient(#000 55%, transparent);
  }
  .cover > :global(.artwork) {
    aspect-ratio: 5 / 2;
  }
  .copy {
    padding: 0.4rem 1.6rem 1.5rem;
  }
  label {
    display: inline-flex;
    align-items: center;
    gap: 0.6rem;
    margin-bottom: 1.4rem;
    cursor: pointer;
  }
  p {
    margin: 0.7rem 0 1rem;
    color: var(--text-2);
    line-height: 1.55;
  }
  .actions {
    justify-content: flex-end;
  }
</style>
