<script lang="ts">
  import { app } from "../store.svelte";
  import { hue, initials } from "../format";
  let {
    id,
    title,
    landscape = false,
    eager = false,
  }: {
    id: string;
    title: string;
    landscape?: boolean;
    eager?: boolean;
  } = $props();
  let visible = $state(false);
  let image = $state<{ key: string; source: string | null } | null>(null);
  let container: HTMLDivElement;
  let key = $derived(`${id}:${landscape}`);
  let source = $derived(image?.key === key ? image.source : undefined);

  $effect(() => {
    if (eager || visible) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) visible = true;
      },
      { rootMargin: "240px" },
    );
    observer.observe(container);
    return () => observer.disconnect();
  });
  $effect(() => {
    if (!eager && !visible) return;
    void app.games;
    const requested = key;
    let live = true;
    void app.artwork(id, landscape).then((value) => {
      if (live) image = { key: requested, source: value };
    });
    return () => {
      live = false;
    };
  });
</script>

<div
  bind:this={container}
  class={["artwork", { landscape }]}
  style:--hue={hue(id)}
>
  {#if source}
    <img src={source} alt="" draggable="false" decoding="async" />
  {:else if source === null}
    <span class="fallback" aria-hidden="true"><b>{initials(title)}</b></span>
  {/if}
</div>

<style>
  .artwork {
    position: relative;
    width: 100%;
    aspect-ratio: 1;
    overflow: hidden;
    background: var(--ink-3);
    container-type: size;
  }
  .landscape {
    aspect-ratio: 16 / 9;
  }
  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
    animation: appear 0.3s ease-out;
  }
  .fallback {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    background:
      linear-gradient(
        108deg,
        transparent 58%,
        hsl(var(--hue) 45% 40% / 0.5) 58% 72%,
        transparent 72% 77%,
        hsl(var(--hue) 45% 40% / 0.28) 77% 83%,
        transparent 83%
      ),
      linear-gradient(
        160deg,
        hsl(var(--hue) 36% 27%),
        hsl(var(--hue) 42% 12%)
      );
  }
  b {
    font-family: var(--font-display);
    font-size: min(36cqh, 36cqw);
    font-weight: 900;
    font-stretch: 125%;
    letter-spacing: -0.035em;
    transform: skewX(-14deg);
    color: #ffffffd9;
  }
  @keyframes appear {
    from {
      opacity: 0;
    }
  }
</style>
