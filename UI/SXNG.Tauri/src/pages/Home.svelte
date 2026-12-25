<script lang="ts">
  import { app } from "../store.svelte";
  import {
    duration,
    relativeDay,
    sessionSeconds,
    shortDay,
    time,
    week,
  } from "../format";
  import GameCard from "../components/GameCard.svelte";
  import Icon from "../components/Icon.svelte";
  import Phase from "../components/Phase.svelte";
  import WeekChart from "../components/WeekChart.svelte";
  import Welcome from "../components/Welcome.svelte";

  const SHELF = 6;
  const t = app.t;
  let shelves = $derived(
    app.recent.length
      ? [
          {
            title: t("Seguir jugando", "Keep playing"),
            games: app.recent.slice(0, SHELF),
          },
          {
            title: t("Por estrenar", "Not played yet"),
            games: app
              .sorted("added")
              .filter((game) => !app.played(game))
              .slice(0, SHELF),
          },
        ].filter((shelf) => shelf.games.length)
      : [
          {
            title: t("Tus títulos", "Your titles"),
            games: app.sorted("added").slice(0, SHELF),
          },
        ],
  );
  let featured = $derived(app.featured);
  let activity = $derived(featured && app.activity[featured.Id]);
  let latest = $derived(app.finished.slice(0, 4));
  let total = $derived(
    week(app.sessions).reduce((sum, entry) => sum + entry.seconds, 0),
  );
</script>

{#if featured}
  <section class="hero" data-game={featured.Id}>
    <h1>{featured.Title}</h1>
    <p>
      {#if app.unavailable.has(featured.Id)}{t(
          "No se encuentra el ejecutable en su ubicación",
          "The executable is not at its location",
        )}
      {:else if !app.runner}{t(
          "El motor no está disponible. Revisa la página Sistema.",
          "The engine is unavailable. Check the System page.",
        )}
      {:else if activity}{t("Última sesión", "Last session")}
        {relativeDay(activity.lastStartedAt)} · {duration(
          activity.totalSeconds,
        )}
        {t("en total", "in total")}
      {:else}{t("Listo para la primera sesión", "Ready for its first session")}{/if}
    </p>
    <div class="actions">
      {#if app.active?.installationId === featured.Id}
        <button
          class="button ghost large"
          disabled={app.busy || app.active.phase === "cancelling"}
          onclick={() => app.cancel()}
          ><Icon name="stop" />{t("Detener", "Stop")}</button
        >
      {:else}
        <button
          class="button primary large"
          data-initial
          disabled={!app.canLaunch(featured)}
          title={app.blocked(featured)}
          onclick={() => app.requestLaunch(featured)}
          ><Icon name="play" />{t("Jugar", "Play")}</button
        >
      {/if}
      <button
        class="button ghost large"
        onclick={() => app.openGame(featured.Id)}
        >{t("Ver título", "View title")}</button
      >
      <button
        class={["icon-button large", { active: featured.IsFavorite }]}
        aria-label={t("Favorito", "Favorite")}
        aria-pressed={featured.IsFavorite}
        onclick={() => app.toggleFavorite(featured)}
        ><Icon name="star" size={20} tone={featured.IsFavorite ? "fill" : "regular"} /></button
      >
    </div>
  </section>

  {#each shelves as shelf, index (shelf.title)}
    <section class="shelf">
      <div class="section-header">
        <h2>{shelf.title}</h2>
        {#if index === 0}
          <button class="link" onclick={() => app.open("library")}
            >{t("Ver biblioteca", "View library")}<Icon
              name="chevron"
              size={15}
            /></button
          >
        {/if}
      </div>
      <div class="cards">
        {#each shelf.games as game (game.Id)}
          <GameCard
            {game}
            landscape
            onfocus={() => (app.highlighted = game.Id)}
          />
        {/each}
      </div>
    </section>
  {/each}

  {#if app.finished.length}
    <div class="columns">
      <section class="panel">
        <div class="section-header">
          <h2>{t("Últimos 7 días", "Last 7 days")}</h2>
          <span class="muted">{total ? duration(total) : ""}</span>
        </div>
        <WeekChart />
      </section>
      <section class="panel">
        <div class="section-header">
          <h2>{t("Últimas sesiones", "Latest sessions")}</h2>
          <button class="link" onclick={() => app.open("activity")}
            >{t("Ver actividad", "View activity")}<Icon
              name="chevron"
              size={15}
            /></button
          >
        </div>
        {#each latest as session (session.id)}
          <div class="session">
            <strong>{session.title}</strong>
            <span class="muted"
              >{shortDay(session.startedAt)}, {time(session.startedAt)}</span
            >
            <span class="muted">{duration(sessionSeconds(session))}</span>
            <Phase phase={session.phase} />
          </div>
        {/each}
      </section>
    </div>
  {/if}
{:else}
  <Welcome />
{/if}

<style>
  .hero {
    text-shadow: 0 0.1rem 1rem #00000073;
    display: flex;
    flex-direction: column;
    justify-content: flex-end;
    align-items: flex-start;
    min-height: clamp(14rem, 41vh, 30rem);
    max-width: 46rem;
  }
  h1 {
    font-size: clamp(2.6rem, 4.6vw, 4.4rem);
    letter-spacing: -0.035em;
    line-height: 1;
    overflow-wrap: anywhere;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    padding-bottom: 0.08em;
  }
  .hero p {
    margin: 0.9rem 0 1.6rem;
    font-size: 1.05rem;
    color: #d3dce1;
  }
  .shelf {
    margin-top: 2.4rem;
  }
  .hero + .shelf {
    margin-top: 3rem;
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(6, minmax(0, 1fr));
    gap: 1.1rem;
  }
  .columns {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 1.25fr);
    gap: 1.1rem;
    margin-top: 2.6rem;
  }
  .session {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 9.5rem 5.5rem 6.8rem;
    align-items: center;
    gap: 0.8rem;
    min-height: 2.95rem;
    font-size: 0.93rem;
  }
  .session + .session {
    border-top: 1px solid var(--line);
  }
  .session strong {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  @container page (max-width: 82rem) {
    .cards {
      grid-template-columns: repeat(4, minmax(0, 1fr));
    }
    .cards > :global(:nth-child(n + 5)) {
      display: none;
    }
    .columns {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @container page (max-width: 57rem) {
    .cards {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
    .cards > :global(:nth-child(n + 4)) {
      display: none;
    }
  }
</style>
