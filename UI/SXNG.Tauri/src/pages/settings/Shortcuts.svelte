<script lang="ts">
  import PadGlyph from "../../components/PadGlyph.svelte";
  import { app } from "../../store.svelte";
  import type { PadButton } from "../../types";
  const t = app.t;
  let keys = $derived<[string[], string][]>([
    [["Ctrl", "K"], t("Buscar títulos y acciones", "Search titles and actions")],
    [
      ["Ctrl", "F"],
      t("Buscar en la biblioteca o en los ajustes", "Search the library or the settings"),
    ],
    [["Ctrl", ","], t("Abrir los ajustes", "Open the settings")],
    [["Ctrl", "1–5"], t("Cambiar de sección", "Change section")],
    [["↑", "↓", "←", "→"], t("Moverse por la pantalla", "Move around the screen")],
    [["Alt", "←"], t("Volver", "Go back")],
    [["F11"], t("Pantalla completa", "Full screen")],
  ]);
  let buttons = $derived<[PadButton[], string][]>([
    [["a"], t("Elegir", "Select")],
    [["b"], t("Volver", "Go back")],
    [["y"], t("Marcar como favorito", "Toggle favorite")],
    [["menu"], t("Jugar", "Play")],
    [["leftBumper", "rightBumper"], t("Cambiar de sección", "Change section")],
    [
      ["leftTrigger", "rightTrigger"],
      t("Cambiar de apartado", "Change subsection"),
    ],
  ]);
</script>

<h3 class="group">{t("Teclado", "Keyboard")}</h3>
<div class="panel">
  {#each keys as [combination, label] (label)}
    <div class="row">
      <span>{label}</span>
      <span class="keys"
        >{#each combination as key (key)}<kbd>{key}</kbd>{/each}</span
      >
    </div>
  {/each}
</div>

<h3 class="group">{t("Mando", "Controller")}</h3>
<div class="panel">
  {#each buttons as [combination, label] (label)}
    <div class="row">
      <span>{label}</span>
      <span class="keys"
        >{#each combination as button (button)}<PadGlyph {button} />{/each}</span
      >
    </div>
  {/each}
</div>

<style>
  .row {
    min-height: 3.1rem;
    padding-block: 0.4rem;
  }
  .keys {
    display: flex;
    gap: 0.35rem;
  }
</style>
