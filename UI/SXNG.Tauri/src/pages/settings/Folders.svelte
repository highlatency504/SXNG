<script lang="ts">
  import Icon from "../../components/Icon.svelte";
  import Setting from "../../components/Setting.svelte";
  import Toggle from "../../components/Toggle.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
</script>

<div class="panel">
  {#each app.folders.folders as path (path)}
    <div class="row">
      <div class="folder">
        <Icon name="folder" tone="duotone" size={22} /><span class="selectable"
          >{path}</span
        >
      </div>
      <button
        class="icon-button"
        disabled={app.busy}
        aria-label={t(`Dejar de buscar en ${path}`, `Stop searching ${path}`)}
        title={t(
          "Quitar la carpeta (los títulos se conservan)",
          "Remove the folder (titles are kept)",
        )}
        onclick={() => app.changeFolders({ type: "remove", path })}
        ><Icon name="close" size={16} /></button
      >
    </div>
  {:else}
    <p class="muted none">
      {t(
        "Añade la carpeta donde guardas tus instalaciones y SXNG encontrará los títulos que contiene.",
        "Add the folder that holds your installations and SXNG will find the titles inside it.",
      )}
    </p>
  {/each}
  <div class="row">
    <button
      class="button primary"
      disabled={app.busy}
      onclick={() => app.add(true)}
      ><Icon name="plus" size={16} />{t("Añadir carpeta", "Add folder")}</button
    >
    <button
      class="button ghost"
      disabled={app.busy || !app.folders.folders.length}
      onclick={() => void app.scanFolders()}
      ><Icon name="refresh" size={16} />{t(
        "Buscar títulos nuevos",
        "Find new titles",
      )}</button
    >
  </div>
</div>

<div class="panel">
  <Toggle
    label={t("Buscar al abrir SXNG", "Search when SXNG opens")}
    help={t(
      "Revisa estas carpetas en segundo plano. Lo que quitaste de la biblioteca no vuelve a aparecer.",
      "Checks these folders in the background. Titles you removed do not come back.",
    )}
    checked={app.folders.scanOnStart}
    onchange={(enabled) =>
      void app.changeFolders({ type: "scanOnStart", enabled })}
  />
</div>

<h3 class="group">{t("Datos", "Data")}</h3>
<div class="panel">
  <Setting
    label={t("Carpeta de datos", "Data folder")}
    help={app.dataDirectory}
  >
    <button
      class="button ghost"
      disabled={app.busy}
      onclick={() => app.openFolder("data")}
      ><Icon name="folder" size={16} />{t("Abrir", "Open")}</button
    >
  </Setting>
  <Setting
    label={t("Historial de sesiones", "Session history")}
    help={t(
      "El tiempo total de cada título se conserva.",
      "The total time of each title is kept.",
    )}
  >
    <button
      class="button ghost"
      disabled={app.busy || !app.finished.length}
      onclick={() => app.requestHistoryClear()}
      ><Icon name="trash" size={16} />{t("Borrar", "Clear")}</button
    >
  </Setting>
</div>

<style>
  .folder {
    display: flex;
    align-items: center;
    gap: 0.9rem;
    overflow-wrap: anywhere;
  }
  .folder :global(svg) {
    color: var(--accent);
  }
  .none {
    padding-block: 1rem;
  }
  .row:last-child {
    justify-content: flex-start;
    gap: 0.7rem;
    flex-wrap: wrap;
  }
</style>
