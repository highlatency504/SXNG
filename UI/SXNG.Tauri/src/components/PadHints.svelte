<script lang="ts">
  import { app } from "../store.svelte";
  const t = app.t;
  let hints = $derived([
    ["A", t("Elegir", "Select")],
    ["B", t("Volver", "Back")],
    ["Y", t("Favorito", "Favorite")],
    ["☰", t("Jugar", "Play")],
    ["LB RB", t("Cambiar sección", "Change section")],
  ]);
</script>

<footer class="hints">
  {#each hints as [button, label] (button)}<span><kbd>{button}</kbd>{label}</span
    >{/each}
</footer>

<style>
  .hints {
    grid-area: hints;
    display: flex;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 0.5rem 1.8rem;
    padding: 0.7rem var(--gutter);
    position: relative;
    z-index: 1;
    border-top: 1px solid var(--pane-line);
    background: var(--float);
    backdrop-filter: var(--blur);
    color: var(--text-2);
    font-size: 0.9rem;
  }
  span {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }
</style>
