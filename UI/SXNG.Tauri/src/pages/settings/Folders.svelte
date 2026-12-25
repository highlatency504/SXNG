<script lang="ts">
  import Icon from "../../components/Icon.svelte";
  import { anchor } from "../../anchor";
  import { api } from "../../bridge";
  import Preference from "../../components/Preference.svelte";
  import SortSelect from "../../components/SortSelect.svelte";
  import Switch from "../../components/Switch.svelte";
  import { SETTINGS } from "../../settings";
  import { app } from "../../store.svelte";
  import type { RemovedTitle } from "../../types";
  const t = app.t;
  const views = [
    ["grid", "grid", "Cuadrícula", "Grid"],
    ["list", "list", "Lista", "List"],
  ] as const;
  const sizes = [
    ["small", "Pequeño", "Small"],
    ["medium", "Mediano", "Medium"],
    ["large", "Grande", "Large"],
  ] as const;
  let removed = $state.raw<RemovedTitle[]>([]);
  $effect(() => {
    void app.games;
    let live = true;
    api.removed().then(
      (titles) => {
        if (live) removed = titles;
      },
      (reason) => app.report(reason),
    );
    return () => {
      live = false;
    };
  });
</script>

<div class="panel" {@attach anchor("folders")}>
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
  <Preference id="scanOnStart">
    {#snippet children(label)}<Switch
        {label}
        checked={app.folders.scanOnStart}
        onchange={(enabled) =>
          void app.changeFolders({ type: "scanOnStart", enabled })}
      />{/snippet}
  </Preference>
</div>

<h3 class="group">{t("Aspecto de la biblioteca", "Library layout")}</h3>
<div class="panel">
  <Preference id="libraryView">
    {#snippet children(label)}
      <div class="segmented" role="group" aria-label={label}>
        {#each views as [id, icon, es, en] (id)}
          <button
            aria-pressed={app.preferences.LibraryView === id}
            onclick={() => app.save({ LibraryView: id })}
            ><Icon name={icon} size={16} />{t(es, en)}</button
          >
        {/each}
      </div>
    {/snippet}
  </Preference>
  <Preference id="coverSize">
    {#snippet children(label)}
      <div class="segmented" role="group" aria-label={label}>
        {#each sizes as [id, es, en] (id)}
          <button
            aria-pressed={app.preferences.CoverSize === id}
            onclick={() => app.save({ CoverSize: id })}>{t(es, en)}</button
          >
        {/each}
      </div>
    {/snippet}
  </Preference>
  <Preference id="librarySort">
    {#snippet children(label)}<SortSelect {label} />{/snippet}
  </Preference>
</div>

<h3 class="group">{t(...SETTINGS.removedTitles.label)}</h3>
<div class="panel" {@attach anchor("removedTitles")}>
  {#each removed as title (title.id)}
    <div class="row">
      <div>
        <strong>{title.title}</strong>
        <small class="selectable path">{title.executablePath}</small>
      </div>
      <button
        class="button ghost"
        disabled={app.busy || !title.available}
        onclick={() => app.drop([title.executablePath])}
        ><Icon name="undo" size={16} />{title.available
          ? t("Devolver", "Bring back")
          : t("No se encuentra", "Not found")}</button
      >
    </div>
  {:else}
    <p class="muted none">
      {t(
        "Los títulos que quites de la biblioteca aparecerán aquí con sus partidas y su configuración.",
        "Titles you remove from the library appear here with their saves and configuration.",
      )}
    </p>
  {/each}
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
  .path {
    overflow-wrap: anywhere;
  }
</style>
