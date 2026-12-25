<script lang="ts">
  import { bytes } from "../format";
  import { STORAGE_PARTS, sum, type Sizes } from "../storage.svelte";
  import { app } from "../store.svelte";
  let {
    value,
    scale = sum(value),
    slim = false,
  }: { value: Sizes; scale?: number; slim?: boolean } = $props();
  let parts = $derived(STORAGE_PARTS.filter(([part]) => value[part] > 0));
  let summary = $derived(
    parts
      .map(([part, es, en]) => `${app.t(es, en)}: ${bytes(value[part])}`)
      .join(", "),
  );
</script>

<span class={["bar", { slim }]} role="img" aria-label={summary || "0 B"}>
  {#each parts as [part, es, en] (part)}
    <span
      class="part"
      style:--part={`var(--part-${part})`}
      style:flex-basis={`${(value[part] / scale) * 100}%`}
      title={`${app.t(es, en)}: ${bytes(value[part])}`}
    ></span>
  {/each}
</span>

<style>
  .bar {
    display: flex;
    gap: 2px;
    width: 100%;
    height: 1.1rem;
    overflow: hidden;
    border-radius: 0.3rem;
    background: var(--field);
  }
  .bar.slim {
    height: 0.5rem;
    border-radius: 0.2rem;
  }
  .part {
    flex: 0 1 auto;
    min-width: 4px;
    background: var(--part);
    transition: flex-basis 0.3s ease-out;
  }
  .part:hover {
    filter: brightness(1.18);
  }
  .part:last-child {
    border-radius: 0 0.3rem 0.3rem 0;
  }
  .slim .part:last-child {
    border-radius: 0 0.2rem 0.2rem 0;
  }
</style>
