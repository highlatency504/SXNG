<script lang="ts">
  import { app } from "../store.svelte";
  import type { PadButton } from "../types";
  import PadGlyph from "./PadGlyph.svelte";
  const t = app.t;
  let { page } = $derived(app.route);
  let hints = $derived<[PadButton[], string][]>([
    [["a"], t("Elegir", "Select")],
    [["b"], t("Volver", "Back")],
    ...(["home", "library", "game"].includes(page)
      ? ([
          [["y"], t("Favorito", "Favorite")],
          [["menu"], t("Jugar", "Play")],
        ] as [PadButton[], string][])
      : []),
    ...(["settings", "game"].includes(page)
      ? ([
          [["leftTrigger", "rightTrigger"], t("Apartado", "Subsection")],
        ] as [PadButton[], string][])
      : []),
    [["leftBumper", "rightBumper"], t("Sección", "Section")],
  ]);
</script>

<footer class="hints">
  {#each hints as [buttons, label] (label)}<span
      >{#each buttons as button (button)}<PadGlyph
          {button}
        />{/each}{label}</span
    >{/each}
</footer>

<style>
  .hints {
    grid-area: hints;
    display: flex;
    justify-content: flex-end;
    flex-wrap: wrap;
    gap: 0.5rem 1.8rem;
    padding: 0.6rem var(--gutter);
    position: relative;
    z-index: 1;
    border-top: 1px solid var(--pane-line);
    background: var(--float);
    backdrop-filter: var(--blur);
    color: var(--text-2);
    font-size: 0.9rem;
  }
  .hints > span {
    display: flex;
    align-items: center;
    gap: 0.45rem;
  }
</style>
