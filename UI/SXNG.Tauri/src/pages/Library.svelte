<script lang="ts" module>
  type Filter = "all" | "favorites" | "unplayed" | "unavailable";
  const memory = $state<{ query: string; filter: Filter }>({
    query: "",
    filter: "all",
  });
</script>

<script lang="ts">
  import { app } from "../store.svelte";
  import { duration, relativeDay } from "../format";
  import Artwork from "../components/Artwork.svelte";
  import GameCard from "../components/GameCard.svelte";
  import Icon from "../components/Icon.svelte";
  import Welcome from "../components/Welcome.svelte";
  import type { Game, LibrarySort } from "../types";

  const t = app.t;
  const normalize = (value: string) =>
    value
      .normalize("NFD")
      .replace(/\p{Diacritic}/gu, "")
      .toLocaleLowerCase();
  const tests: Record<Filter, (game: Game) => boolean> = {
    all: () => true,
    favorites: (game) => game.IsFavorite,
    unplayed: (game) => !app.activity[game.Id],
    unavailable: (game) => app.unavailable.has(game.Id),
  };
  let filters = $derived(
    (
      [
        ["all", t("Todos", "All")],
        ["favorites", t("Favoritos", "Favorites")],
        ["unplayed", t("Sin jugar", "Not played")],
        ["unavailable", t("No disponibles", "Unavailable")],
      ] as [Filter, string][]
    )
      .map(([id, label]) => ({
        id,
        label,
        count: app.games.filter(tests[id]).length,
      }))
      .filter(
        (entry) =>
          entry.id === "all" || entry.count || entry.id === memory.filter,
      ),
  );
  let visible = $derived(
    app
      .sorted(app.preferences.LibrarySort)
      .filter(
        (game) =>
          tests[memory.filter](game) &&
          normalize(game.Title).includes(normalize(memory.query.trim())),
      ),
  );
  function lastSession(game: Game) {
    const played = app.played(game);
    return played ? relativeDay(played) : t("Sin jugar", "Not played");
  }
  function playTime(game: Game) {
    const activity = app.activity[game.Id];
    return activity ? duration(activity.totalSeconds) : "—";
  }
  let list = $derived(app.preferences.LibraryView === "list");
</script>

{#if app.games.length}
  <header class="page-header">
    <div>
      <h1>{t("Biblioteca", "Library")}</h1>
    </div>
    <div class="actions">
      <button
        class="button ghost"
        disabled={app.busy}
        onclick={() => app.add(false)}
        ><Icon name="file" size={16} />{t("Ejecutable", "Executable")}</button
      >
      <button
        class="button primary"
        disabled={app.busy}
        onclick={() => app.add(true)}
        ><Icon name="plus" size={16} />{t(
          "Añadir carpeta",
          "Add folder",
        )}</button
      >
    </div>
  </header>

  <div class="toolbar">
    <div class="tools">
      <div
        class="segmented"
        role="group"
        aria-label={t("Filtrar títulos", "Filter titles")}
      >
        {#each filters as filter (filter.id)}
          <button
            aria-pressed={memory.filter === filter.id}
            onclick={() => (memory.filter = filter.id)}
            >{filter.label}<span class="count">{filter.count}</span></button
          >
        {/each}
      </div>
      <div class="find">
        <label class="filter">
          <Icon name="search" size={16} />
          <input
            type="search"
            aria-label={t("Filtrar por nombre", "Filter by name")}
            placeholder={t("Filtrar por nombre", "Filter by name")}
            spellcheck="false"
            bind:value={memory.query}
          />
        </label>
        <select
          aria-label={t("Ordenar por", "Sort by")}
          value={app.preferences.LibrarySort}
          onchange={(event) =>
            void app.save({
              LibrarySort: event.currentTarget.value as LibrarySort,
            })}
        >
          <option value="recent">{t("Jugados hace poco", "Recently played")}</option>
          <option value="title">{t("Nombre", "Name")}</option>
          <option value="added">{t("Añadidos hace poco", "Recently added")}</option>
          <option value="playtime">{t("Tiempo de juego", "Play time")}</option>
        </select>
        <div class="segmented" role="group" aria-label={t("Vista", "View")}>
          <button
            aria-label={t("Cuadrícula", "Grid")}
            aria-pressed={!list}
            onclick={() => void app.save({ LibraryView: "grid" })}
            ><Icon name="grid" size={16} /></button
          >
          <button
            aria-label={t("Lista", "List")}
            aria-pressed={list}
            onclick={() => void app.save({ LibraryView: "list" })}
            ><Icon name="list" size={16} /></button
          >
        </div>
      </div>
    </div>
  </div>

  {#if !visible.length}
    <section class="empty">
      <Icon name="search" size={30} />
      <h2>{t("Ningún título coincide", "No title matches")}</h2>
      <button
        class="button ghost"
        onclick={() => {
          memory.query = "";
          memory.filter = "all";
        }}>{t("Quitar filtros", "Clear filters")}</button
      >
    </section>
  {:else if list}
    <div class="list">
      <div class="head" aria-hidden="true">
        <span>{t("Título", "Title")}</span><span>{t("Versión", "Version")}</span
        ><span>{t("Última sesión", "Last session")}</span><span
          >{t("Tiempo", "Time")}</span
        >
      </div>
      {#each visible as game (game.Id)}
        <div
          class={["entry", { missing: app.unavailable.has(game.Id) }]}
          data-game={game.Id}
        >
          <button
            class="line"
            onclick={() => app.openGame(game.Id)}
            oncontextmenu={(event) => app.showMenu(event, game)}
          >
            <span class="name"
              ><Artwork id={game.Id} title={game.Title} /><strong
                >{game.Title}</strong
              >{#if game.IsFavorite}<Icon
                  name="star"
                  size={14}
                  tone="fill"
                />{/if}</span
            >
            <span>{game.Version ?? "—"}</span>
            <span
              >{app.unavailable.has(game.Id)
                ? t("No disponible", "Unavailable")
                : lastSession(game)}</span
            >
            <span>{playTime(game)}</span>
          </button>
          <button
            class="icon-button"
            tabindex="-1"
            disabled={!app.canLaunch(game)}
            aria-label={t(`Jugar a ${game.Title}`, `Play ${game.Title}`)}
            onclick={() => app.requestLaunch(game)}
            ><Icon name="play" size={17} /></button
          >
          <button
            class="icon-button"
            tabindex="-1"
            aria-label={t("Más opciones", "More options")}
            onclick={(event) => app.showMenu(event, game)}
            ><Icon name="more" /></button
          >
        </div>
      {/each}
    </div>
  {:else}
    <div class="cards">
      {#each visible as game (game.Id)}<GameCard {game} />{/each}
    </div>
  {/if}
{:else}
  <Welcome />
{/if}

<style>
  .toolbar {
    container-type: inline-size;
    margin-bottom: 1.8rem;
  }
  .tools {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.7rem;
  }
  .find {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    flex: 1 1 31rem;
    gap: 0.7rem;
    min-width: 0;
  }
  .find > :not(.filter) {
    flex-shrink: 0;
  }
  .count {
    color: var(--text-3);
    font-variant-numeric: tabular-nums;
  }
  .filter {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    flex: 1 1 11rem;
    min-width: 0;
    max-width: 19rem;
    height: 2.5rem;
    padding: 0 0.8rem;
    border: 1px solid var(--line-2);
    border-radius: 0.6rem;
    background: var(--field);
    color: var(--text-2);
  }
  .filter:focus-within {
    border-color: var(--accent);
  }
  .filter input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
  }
  @container (max-width: 64rem) {
    .filter {
      max-width: none;
    }
  }
  .cards {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(11.5rem, 1fr));
    gap: 1.8rem 1.25rem;
  }
  .head,
  .line {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 7.5rem 9.5rem 6.5rem;
    align-items: center;
    gap: 1rem;
  }
  .head {
    padding: 0 6rem 0.6rem 0.7rem;
    border-bottom: 1px solid var(--line);
    color: var(--text-3);
    font-size: 0.86rem;
  }
  .entry {
    display: flex;
    align-items: center;
    gap: 0.25rem;
    padding-right: 0.6rem;
    border-bottom: 1px solid var(--line);
  }
  .entry:hover {
    background: var(--ink-2);
  }
  .line {
    flex: 1;
    min-width: 0;
    padding: 0.6rem 0.7rem;
    border: 0;
    border-radius: 0.5rem;
    background: transparent;
    text-align: left;
    color: var(--text-2);
    font-size: 0.93rem;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 0.95rem;
    min-width: 0;
    color: var(--accent);
  }
  .name :global(.artwork) {
    width: 2.9rem;
    flex-shrink: 0;
    border-radius: 0.45rem;
  }
  .missing .name :global(.artwork) {
    filter: grayscale(1);
    opacity: 0.45;
  }
  strong {
    color: var(--text);
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
