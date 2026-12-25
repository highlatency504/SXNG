<script lang="ts">
  import { app } from "../store.svelte";
  import { duration, relativeDay } from "../format";
  import Artwork from "./Artwork.svelte";
  import Icon from "./Icon.svelte";
  import type { Game } from "../types";
  let {
    game,
    landscape = false,
    onfocus,
  }: { game: Game; landscape?: boolean; onfocus?: () => void } = $props();
  let activity = $derived(app.activity[game.Id]);
  let missing = $derived(app.unavailable.has(game.Id));
  let running = $derived(app.active?.installationId === game.Id);
  const t = app.t;
</script>

<article class={["card", { missing }]} data-game={game.Id}>
  <button
    class="open"
    {onfocus}
    onclick={() => app.openGame(game.Id)}
    oncontextmenu={(event) => app.showMenu(event, game)}
  >
    <span class="cover">
      <Artwork id={game.Id} title={game.Title} {landscape} />
      {#if game.IsFavorite}<span class="star"
          ><Icon name="star" size={14} tone="fill" /><span class="sr-only"
            >{t("Favorito", "Favorite")}</span
          ></span
        >{/if}
    </span>
    <strong>{game.Title}</strong>
    <small class={{ live: running }}>
      {#if running}{t("En ejecución", "Running")}
      {:else if missing}{t("No disponible", "Unavailable")}
      {:else if activity}{duration(activity.totalSeconds)} · {relativeDay(
          activity.lastStartedAt,
        )}
      {:else}{t("Sin jugar", "Not played")}{/if}
    </small>
  </button>
  {#if app.canLaunch(game)}
    <button
      class="play"
      tabindex="-1"
      aria-label={t(`Jugar a ${game.Title}`, `Play ${game.Title}`)}
      onclick={() => app.requestLaunch(game)}><Icon name="play" size={18} /></button
    >
  {/if}
</article>

<style>
  .card {
    position: relative;
    min-width: 0;
  }
  .open {
    display: block;
    width: 100%;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
  }
  .cover {
    position: relative;
    display: block;
    border-radius: 0.8rem;
    overflow: hidden;
    box-shadow: 0 0.8rem 2rem #0000004d;
    transition:
      transform 0.18s ease-out,
      box-shadow 0.18s;
  }
  .cover::after {
    content: "";
    position: absolute;
    inset: 0;
    border: 1px solid #ffffff24;
    border-top-color: #ffffff4d;
    border-radius: inherit;
    background: linear-gradient(
        108deg,
        transparent 38%,
        #ffffff38 46% 52%,
        #ffffff14 52% 56%,
        transparent 62%
      )
      130% 0 / 320% 100% no-repeat;
    transition: background-position 0.55s ease-out;
  }
  .card:hover .cover {
    transform: translateY(-0.25rem);
    box-shadow: 0 1.3rem 2.6rem #00000080;
  }
  .card:hover .cover::after,
  .open:focus-visible .cover::after {
    background-position: -20% 0;
  }
  .open:focus-visible {
    outline: none;
  }
  .open:focus-visible .cover {
    box-shadow:
      0 0 0 2px var(--ink-1),
      0 0 0 5px var(--accent);
  }
  .missing .cover :global(.artwork) {
    filter: grayscale(1);
    opacity: 0.45;
  }
  strong,
  small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  strong {
    margin-top: 0.75rem;
    font-weight: 600;
    font-size: 0.97rem;
  }
  small {
    margin-top: 0.2rem;
    color: var(--text-2);
  }
  small.live {
    color: var(--accent);
  }
  .star {
    position: absolute;
    top: 0.55rem;
    left: 0.55rem;
    display: grid;
    padding: 0.3rem;
    border-radius: 0.4rem;
    background: #05080b8c;
    backdrop-filter: blur(0.5rem);
    color: var(--accent);
  }
  .play {
    position: absolute;
    top: 0.55rem;
    right: 0.55rem;
    display: grid;
    place-items: center;
    width: 2.5rem;
    height: 2.5rem;
    border: 0;
    border-radius: 50%;
    background: var(--accent);
    color: var(--accent-ink);
    box-shadow: 0 0.4rem 1.1rem #0008;
    opacity: 0;
    transform: scale(0.86);
    transition:
      opacity 0.14s,
      transform 0.14s ease-out;
  }
  .card:hover .play {
    opacity: 1;
    transform: none;
  }
  .play:hover {
    background: var(--accent-2);
  }
</style>
