<script lang="ts">
  import { anchor } from "../../anchor";
  import Artwork from "../../components/Artwork.svelte";
  import Icon from "../../components/Icon.svelte";
  import Preference from "../../components/Preference.svelte";
  import { sectionKeys, SETTINGS } from "../../settings";
  import { app } from "../../store.svelte";
  const t = app.t;
  const resettable = sectionKeys();
  let trusted = $derived(app.games.filter((game) => game.IsTrusted));
</script>

<div class="panel">
  <Preference id="language">
    {#snippet children(label)}
      <select
        aria-label={label}
        value={app.preferences.Language}
        onchange={(event) =>
          app.save({
            Language: event.currentTarget.value === "en" ? "en" : "es",
          })}
        ><option value="es">Español</option><option value="en">English</option
        ></select
      >
    {/snippet}
  </Preference>
</div>

<h3 class="group">{t("Al abrir SXNG", "When SXNG opens")}</h3>
<div class="panel">
  <Preference id="startupPage">
    {#snippet children(label)}
      <select
        aria-label={label}
        value={app.preferences.StartupPage}
        onchange={(event) =>
          app.save({ StartupPage: event.currentTarget.value === "1" ? 1 : 0 })}
        ><option value={0}>{t("Inicio", "Home")}</option><option value={1}
          >{t("Biblioteca", "Library")}</option
        ></select
      >
    {/snippet}
  </Preference>
  <Preference id="startMaximized" />
</div>

<h3 class="group">{t("Al jugar", "While playing")}</h3>
<div class="panel">
  <Preference id="minimizeOnLaunch" />
  <div class="row trusted" {@attach anchor("trustedTitles")}>
    <div>
      <strong>{t(...SETTINGS.trustedTitles.label)}</strong>
      <small
        >{trusted.length
          ? t(
              "Marcaste «No volver a preguntar» en estos títulos.",
              "You chose “Do not ask again” for these titles.",
            )
          : t(
              "Ninguno. Puedes marcarlo al iniciar un título.",
              "None. You can choose it when starting a title.",
            )}</small
      >
    </div>
    {#if trusted.length}
      <ul>
        {#each trusted as game (game.Id)}
          <li>
            <Artwork id={game.Id} title={game.Title} />
            <span>{game.Title}</span>
            <button
              class="icon-button"
              disabled={app.busy}
              aria-label={t(
                `Volver a preguntar al iniciar ${game.Title}`,
                `Ask again when starting ${game.Title}`,
              )}
              title={t("Volver a preguntar", "Ask again")}
              onclick={() => app.setTrusted(game, false)}
              ><Icon name="close" size={14} /></button
            >
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

<div class="panel">
  <Preference id="resetAll">
    <button
      class="button ghost"
      disabled={!app.modified(resettable)}
      onclick={() =>
        app.restore(resettable, t("Ajustes restablecidos", "Settings reset"))}
      ><Icon name="undo" size={16} />{t("Restablecer", "Reset")}</button
    >
  </Preference>
</div>

<style>
  ul {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem;
    width: 100%;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-width: 0;
    padding: 0.25rem 0.25rem 0.25rem 0.35rem;
    border: 1px solid var(--line);
    border-radius: 0.65rem;
    background: var(--field);
  }
  li :global(.artwork) {
    width: 1.9rem;
    flex-shrink: 0;
    border-radius: 0.35rem;
  }
  li span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  li .icon-button {
    width: 1.9rem;
    height: 1.9rem;
  }
</style>
