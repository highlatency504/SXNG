<script lang="ts">
  import { app } from "../store.svelte";
  import { clock, phaseLabel, sessionSeconds } from "../format";
  import Artwork from "./Artwork.svelte";
  import Icon from "./Icon.svelte";
  import type { Session } from "../types";
  let { session }: { session: Session } = $props();
  const t = app.t;
</script>

<section class="dock" aria-label={t("Sesión en curso", "Current session")}>
  <button
    class="title"
    onclick={() => app.openGame(session.installationId)}
    disabled={!app.games.some((game) => game.Id === session.installationId)}
  >
    <Artwork id={session.installationId} title={session.title} eager />
    <span>
      <strong>{session.title}</strong>
      <small data-phase={session.phase}>{phaseLabel(session.phase)}</small>
    </span>
  </button>
  <time>{clock(sessionSeconds(session))}</time>
  <button
    class="button ghost"
    disabled={app.busy || session.phase === "cancelling"}
    onclick={() => app.cancel()}
    ><Icon name="stop" size={15} />{t("Detener", "Stop")}</button
  >
</section>

<style>
  .dock {
    grid-area: dock;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 1.4rem;
    margin: 0 0.8rem 0.8rem;
    padding: 0.6rem 0.9rem;
    border: 1px solid color-mix(in srgb, var(--accent) 42%, var(--pane-line));
    border-radius: 1.05rem;
    background: var(--float);
    backdrop-filter: var(--blur);
    box-shadow: var(--pane-light);
  }
  .title {
    display: flex;
    align-items: center;
    gap: 0.8rem;
    flex: 1;
    min-width: 0;
    padding: 0;
    border: 0;
    background: transparent;
    text-align: left;
  }
  .title:disabled {
    opacity: 1;
  }
  .title :global(.artwork) {
    width: 2.7rem;
    border-radius: 0.45rem;
    flex-shrink: 0;
  }
  span {
    min-width: 0;
  }
  strong,
  small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  small {
    margin-top: 0.15rem;
    color: var(--accent);
  }
  small[data-phase="cancelling"] {
    color: var(--warn);
  }
  time {
    font-family: var(--font-display);
    font-size: 1.35rem;
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
</style>
