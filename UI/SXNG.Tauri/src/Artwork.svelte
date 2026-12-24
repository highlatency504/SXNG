<script lang="ts">
  import { onMount } from "svelte";
  import { api } from "./bridge";
  import Icon from "./Icon.svelte";
  let {
    id,
    title,
    landscape = false,
  }: { id: string; title: string; landscape?: boolean } = $props();
  let image = $state<string | null>(null);
  let visible = $state(false);
  let container: HTMLDivElement;
  onMount(() => {
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((entry) => entry.isIntersecting)) {
          visible = true;
          observer.disconnect();
        }
      },
      { rootMargin: "180px" },
    );
    observer.observe(container);
    return () => {
      observer.disconnect();
    };
  });
  $effect(() => {
    if (!visible) return;
    const current = id;
    const wide = landscape;
    let live = true;
    image = null;
    void api
      .artwork(current, wide)
      .then((value) => {
        if (live) image = value;
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  });
</script>

<div bind:this={container} class={["artwork", { landscape }]}>
  {#if image}<img src={image} alt="" draggable="false" />{:else}
    <span class="art-placeholder" aria-hidden="true"
      ><Icon name="gamepad" size={landscape ? 46 : 25} /></span
    >
  {/if}
  <span class="sr-only">{title}</span>
</div>
