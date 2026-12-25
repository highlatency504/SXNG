<script lang="ts">
  import { fade } from "svelte/transition";
  import { app } from "../store.svelte";
  import Artwork from "./Artwork.svelte";
  import type { Game } from "../types";
  let {
    game,
    stage,
    compact,
    opacity,
  }: {
    game: Game | undefined;
    stage: Game | undefined;
    compact: boolean;
    opacity: number;
  } = $props();
  const still = matchMedia("(prefers-reduced-motion: reduce)");
  let duration = $derived(
    app.preferences.Animations && !still.matches ? 450 : 0,
  );
</script>

<div class="backdrop" aria-hidden="true">
  {#if app.preferences.UseGlass && app.preferences.AmbientArtwork && game}
    {#key game.Id}
      <div class="ambient" transition:fade={{ duration }}>
        <Artwork id={game.Id} title="" landscape eager />
      </div>
    {/key}
  {/if}
  <div class={["veil", { calm: !stage }]}></div>
  {#if stage}
    <div class={["stage", { compact }]} style:opacity>
      {#key stage.Id}
        <div class="picture" transition:fade={{ duration }}>
          <Artwork id={stage.Id} title="" landscape eager />
        </div>
      {/key}
      <div class="slab"></div>
      <div class="slit"></div>
    </div>
  {/if}
</div>

<style>
  .backdrop {
    position: fixed;
    inset: 0;
    overflow: hidden;
    background:
      radial-gradient(
        70rem 46rem at 92% -12%,
        rgb(from var(--accent) r g b / 0.2),
        transparent 70%
      ),
      radial-gradient(
        60rem 44rem at -8% 108%,
        rgb(46 96 190 / 0.26),
        transparent 70%
      ),
      var(--ink-1);
  }
  :global([data-surface="graphite"]) .backdrop {
    background: var(--ink-1);
  }
  .ambient {
    position: absolute;
    top: 50%;
    left: 50%;
    width: 12.5vw;
    height: 12.5vh;
    margin: -6.25vh 0 0 -6.25vw;
    filter: blur(0.75rem) saturate(1.6)
      brightness(calc(0.5 * var(--ambient, 1)));
    scale: 10.5;
    will-change: transform;
  }
  .ambient > :global(.artwork),
  .picture > :global(.artwork) {
    position: absolute;
    inset: 0;
    aspect-ratio: auto;
    height: 100%;
    background: transparent;
  }
  .ambient :global(b),
  .picture :global(b) {
    display: none;
  }
  .veil {
    position: absolute;
    inset: 0;
    background: linear-gradient(rgb(8 11 15 / 0.4), rgb(8 11 15 / 0.66));
    transition: background-color 0.4s;
  }
  .veil.calm {
    background-color: rgb(8 11 15 / 0.42);
  }
  :global([data-surface="graphite"]) .veil {
    display: none;
  }
  .stage {
    position: absolute;
    inset: 0 0 auto;
    height: min(46rem, 84vh);
    overflow: hidden;
    mask-image: linear-gradient(#000 52%, transparent);
  }
  .stage.compact {
    height: 30rem;
  }
  .picture {
    position: absolute;
    inset: 0;
  }
  .picture :global(img) {
    object-position: 50% 32%;
  }
  .picture::after {
    content: "";
    position: absolute;
    inset: 0;
    background:
      linear-gradient(rgb(6 8 11 / 0.55), transparent 24%),
      linear-gradient(transparent 46%, rgb(6 8 11 / 0.76) 80%);
  }
  .slab,
  .slit {
    position: absolute;
    inset-block: 0;
    transform: skewX(-20deg);
    transform-origin: 0 0;
  }
  .slab {
    left: -40vw;
    width: 100vw;
    background: linear-gradient(
      90deg,
      rgb(8 11 15 / 0.58) 80%,
      rgb(8 11 15 / 0.2)
    );
    backdrop-filter: blur(2.4rem) saturate(1.7) brightness(0.6);
    box-shadow:
      inset -1px 0 0 rgb(255 255 255 / 0.34),
      1.4rem 0 3.4rem rgb(0 0 0 / 0.34);
  }
  .slit {
    left: calc(60vw + 0.9rem);
    width: 3.4rem;
    background: linear-gradient(
      90deg,
      rgb(255 255 255 / 0.13),
      rgb(255 255 255 / 0.03)
    );
    backdrop-filter: blur(0.6rem) saturate(1.5) brightness(1.08);
    box-shadow:
      inset 1px 0 0 rgb(255 255 255 / 0.24),
      inset -1px 0 0 rgb(255 255 255 / 0.12);
  }
  :global([data-surface="graphite"]) .slab {
    background: var(--ink-1);
    backdrop-filter: none;
    box-shadow: inset -1px 0 0 var(--line-3);
  }
  :global([data-surface="graphite"]) .slit {
    background: color-mix(in srgb, var(--ink-1) 72%, transparent);
    backdrop-filter: none;
    box-shadow: none;
  }
</style>
