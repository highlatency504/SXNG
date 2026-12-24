<script lang="ts">
  import { app } from "../store.svelte";
  import {
    date,
    day,
    duration,
    relativeDay,
    sessionSeconds,
    time,
  } from "../format";
  import Icon from "../components/Icon.svelte";
  import Phase from "../components/Phase.svelte";
  import Executable from "./Executable.svelte";
  import TitleProfile from "./TitleProfile.svelte";
  import type { Game, GameTab } from "../types";
  let { game, tab }: { game: Game; tab: GameTab } = $props();
  const t = app.t;
  const tabs: [GameTab, string, string][] = [
    ["overview", "Resumen", "Overview"],
    ["profile", "Configuración", "Configuration"],
    ["executable", "Ejecutable", "Executable"],
  ];
  let activity = $derived(app.activity[game.Id]);
  let missing = $derived(app.unavailable.has(game.Id));
  let running = $derived(
    app.active?.installationId === game.Id ? app.active : undefined,
  );
  let sessions = $derived(
    app.finished
      .filter((session) => session.installationId === game.Id)
      .slice(0, 6),
  );
</script>

<header class="hero" data-game={game.Id}>
  <button
    class="link back"
    title={t("Volver (Alt+←)", "Back (Alt+←)")}
    onclick={() => app.goBack()}
    ><Icon name="back" size={16} />{t("Volver", "Back")}</button
  >
  <h1>{game.Title}</h1>
  <div class="actions">
    {#if running}
      <button
        class="button ghost large"
        data-initial
        disabled={app.busy || running.phase === "cancelling"}
        onclick={() => app.cancel()}
        ><Icon name="stop" />{t("Detener sesión", "Stop session")}</button
      >
    {:else}
      <button
        class="button primary large"
        data-initial
        disabled={!app.canLaunch(game)}
        title={app.blocked(game)}
        onclick={() => app.requestLaunch(game)}
        ><Icon name="play" />{t("Jugar", "Play")}</button
      >
    {/if}
    <button
      class={["icon-button large", { active: game.IsFavorite }]}
      aria-label={t("Favorito", "Favorite")}
      aria-pressed={game.IsFavorite}
      onclick={() => app.toggleFavorite(game)}
      ><Icon name="star" size={20} tone={game.IsFavorite ? "fill" : "regular"} /></button
    >
    <button
      class="icon-button large"
      aria-label={t("Más opciones", "More options")}
      aria-haspopup="menu"
      onclick={(event) => app.showMenu(event, game)}
      ><Icon name="more" size={20} /></button
    >
    <dl class="figures">
      <div>
        <dt>{t("Tiempo de juego", "Play time")}</dt>
        <dd>{activity ? duration(activity.totalSeconds) : "—"}</dd>
      </div>
      <div>
        <dt>{t("Sesiones", "Sessions")}</dt>
        <dd>{activity?.sessions ?? 0}</dd>
      </div>
      <div>
        <dt>{t("Última sesión", "Last session")}</dt>
        <dd>{activity ? relativeDay(activity.lastStartedAt) : "—"}</dd>
      </div>
    </dl>
  </div>
</header>

{#if missing}
  <div class="notice">
    <Icon name="warning" /><span
      >{t(
        "No se encuentra el ejecutable. Conecta la unidad o vuelve a añadir la instalación desde su nueva ubicación.",
        "The executable cannot be found. Connect the drive or add the installation again from its new location.",
      )}</span
    >
  </div>
{/if}

<div class="tabs segmented" role="tablist">
  {#each tabs as [id, es, en] (id)}
    <button
      role="tab"
      aria-selected={tab === id}
      onclick={() => app.showTab(id)}>{t(es, en)}</button
    >
  {/each}
</div>

{#if tab === "profile"}
  {#key game.Id}<TitleProfile {game} />{/key}
{:else if tab === "executable"}
  {#key game.Id}<Executable {game} />{/key}
{:else}
  <div class="columns">
    <section class="panel">
      <h2>{t("Sesiones", "Sessions")}</h2>
      {#each sessions as session (session.id)}
        <div class="session">
          <span>{day(session.startedAt)}, {time(session.startedAt)}</span>
          <span class="muted">{duration(sessionSeconds(session))}</span>
          <Phase phase={session.phase} />
        </div>
      {:else}
        <p class="muted quiet">
          {t(
            "Todavía no hay sesiones de este título.",
            "This title has no sessions yet.",
          )}
        </p>
      {/each}
    </section>
    <section class="panel">
      <h2>{t("Instalación", "Installation")}</h2>
      <dl class="facts">
        <div>
          <dt>{t("Versión", "Version")}</dt>
          <dd class="selectable">
            {game.Version ?? t("Sin declarar", "Not declared")}
          </dd>
        </div>
        <div>
          <dt>{t("ID de título", "Title ID")}</dt>
          <dd class="selectable">
            {game.TitleId ?? t("Sin declarar", "Not declared")}
          </dd>
        </div>
        <div>
          <dt>{t("Añadido", "Added")}</dt>
          <dd>{date(game.ImportedAt)}</dd>
        </div>
        <div class="path">
          <dt>{t("Ubicación", "Location")}</dt>
          <dd class="selectable">{game.ExecutablePath}</dd>
        </div>
      </dl>
      <div class="actions">
        <button
          class="button ghost"
          disabled={missing || app.busy}
          onclick={() => app.openFolder("installation", game.Id)}
          ><Icon name="folder" size={16} />{t(
            "Abrir ubicación",
            "Open location",
          )}</button
        >
        <button
          class="button ghost"
          disabled={app.busy}
          onclick={() => app.openFolder("saves", game.Id)}
          ><Icon name="save" size={16} />{t("Partidas", "Saves")}</button
        >
      </div>
    </section>
  </div>
{/if}

<style>
  .back {
    align-self: flex-start;
    margin: 0 0 0.7rem -0.5rem;
    color: var(--text-2);
  }
  .back:hover {
    color: var(--text);
  }
  .hero {
    text-shadow: 0 0.1rem 1rem #00000073;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    min-height: 15rem;
    margin-bottom: 2rem;
  }
  h1 {
    margin-bottom: 1.4rem;
    max-width: 18ch;
    font-size: clamp(2.3rem, 3.8vw, 3.5rem);
    letter-spacing: -0.035em;
    line-height: 1;
    overflow-wrap: anywhere;
  }
  .figures {
    display: flex;
    gap: 2.2rem;
    margin-left: 1.6rem;
  }
  dt {
    color: var(--text-2);
    font-size: 0.86rem;
  }
  .figures dd::first-letter {
    text-transform: uppercase;
  }
  .figures dd {
    margin-top: 0.15rem;
    font-size: 1.12rem;
    font-weight: 600;
  }
  .tabs {
    margin-bottom: 1.4rem;
  }
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1.2fr) minmax(0, 1fr);
    gap: 1.1rem;
    align-items: start;
  }
  .panel h2 {
    margin-bottom: 0.9rem;
  }
  .session {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 6rem 7rem;
    align-items: center;
    gap: 1rem;
    min-height: 3rem;
  }
  .session + .session,
  .facts > div + div {
    border-top: 1px solid var(--line);
  }
  .facts > div {
    display: flex;
    justify-content: space-between;
    gap: 1.5rem;
    padding: 0.75rem 0;
  }
  .facts dt {
    font-size: 0.95rem;
  }
  .facts dd {
    text-align: right;
    overflow-wrap: anywhere;
  }
  .facts .path {
    display: block;
  }
  .path dd {
    margin-top: 0.35rem;
    text-align: left;
    color: var(--text-2);
    line-height: 1.5;
  }
  .panel .actions {
    margin-top: 0.7rem;
  }
  @media (max-width: 1100px) {
    .columns {
      grid-template-columns: minmax(0, 1fr);
    }
    .figures {
      flex-basis: 100%;
      margin: 0.8rem 0 0;
    }
  }
</style>
