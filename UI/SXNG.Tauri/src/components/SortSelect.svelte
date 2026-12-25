<script lang="ts">
  import { app } from "../store.svelte";
  import type { LibrarySort } from "../types";
  let { label }: { label: string } = $props();
  const t = app.t;
</script>

<select
  aria-label={label}
  value={app.preferences.LibrarySort}
  onchange={(event) =>
    app.save({ LibrarySort: event.currentTarget.value as LibrarySort })}
>
  <option value="recent">{t("Jugados hace poco", "Recently played")}</option>
  <option value="title">{t("Nombre", "Name")}</option>
  <option value="added">{t("Añadidos hace poco", "Recently added")}</option>
  <option value="playtime">{t("Tiempo de juego", "Play time")}</option>
</select>
