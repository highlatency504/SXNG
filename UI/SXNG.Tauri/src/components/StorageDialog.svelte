<script lang="ts">
  import { bytes, day, time } from "../format";
  import { STORAGE_PARTS, sizes, storage } from "../storage.svelte";
  import { app } from "../store.svelte";
  import type { Backup } from "../types";
  import Artwork from "./Artwork.svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  let { id }: { id: string } = $props();
  const t = app.t;
  let title = $derived(storage.title(id));
  let usage = $derived(storage.find(id));
  let value = $derived(sizes(usage));
  let running = $derived(app.active?.installationId === id);
  let locked = $derived(app.busy || running);
  let dialog: HTMLElement;
  $effect(() => {
    void storage.load();
  });
  function when(copy: Backup) {
    return `${day(copy.createdAt)}, ${time(copy.createdAt)}`;
  }
  function files(copy: Backup) {
    return copy.files === 1
      ? t("1 archivo", "1 file")
      : t(`${copy.files} archivos`, `${copy.files} files`);
  }
</script>

<Dialog
  size="wide"
  label={t(`Partidas y datos de ${title}`, `Saves and data of ${title}`)}
  onclose={() => {
    if (app.space === id) app.space = null;
  }}
>
  <div class="space" bind:this={dialog}>
    <header>
      <Artwork {id} {title} eager />
      <div>
        <h2>{title}</h2>
        <p class="muted">{t("Partidas y datos", "Saves and data")}</p>
      </div>
      <button
        class="icon-button"
        aria-label={t("Cerrar", "Close")}
        onclick={() => dialog.closest("dialog")?.close()}
        ><Icon name="close" size={18} /></button
      >
    </header>

    {#if storage.failure}<div class="notice" role="alert">
        <Icon name="warning" /><span class="selectable">{storage.failure}</span>
      </div>{/if}
    {#if running}<div class="notice">
        <Icon name="info" /><span
          >{t(
            "Detén la sesión para copiar o restaurar las partidas.",
            "Stop the session to copy or restore the saves.",
          )}</span
        >
      </div>{/if}

    <dl class="parts">
      {#each STORAGE_PARTS as [part, es, en] (part)}
        <div style:--part={`var(--part-${part})`}>
          <dt>{t(es, en)}</dt>
          <dd>{bytes(value[part])}</dd>
          {#if part === "cache" || part === "logs"}
            <button
              class="link"
              disabled={locked || !value[part]}
              onclick={() => storage.requestClear(part, id)}
              >{part === "cache"
                ? t("Vaciar", "Clear")
                : t("Borrar", "Clear")}</button
            >
          {:else}
            <button
              class="link"
              disabled={app.busy || !value[part]}
              onclick={() => app.openFolder(part, id)}
              >{t("Abrir", "Open")}</button
            >
          {/if}
        </div>
      {/each}
    </dl>

    <div class="section-header">
      <h3>{t("Copias de las partidas", "Save copies")}</h3>
      <button
        class="button primary"
        data-initial
        disabled={locked || !value.saves}
        onclick={() => storage.copy(id)}
        ><Icon name="plus" size={16} />{t("Crear copia", "Create copy")}</button
      >
    </div>
    <ul>
      {#each usage?.backups ?? [] as copy (copy.id)}
        <li>
          <div>
            <strong>{when(copy)}</strong>
            <small
              >{bytes(copy.bytes)}, {files(copy)}{copy.automatic
                ? t(", automática", ", automatic")
                : ""}</small
            >
          </div>
          <button
            class="button ghost"
            disabled={locked}
            onclick={() => storage.requestRestore(id, copy, when(copy))}
            ><Icon name="undo" size={16} />{t("Restaurar", "Restore")}</button
          >
          <button
            class="icon-button"
            disabled={app.busy}
            aria-label={t(
              `Eliminar la copia: ${when(copy)}`,
              `Delete the copy: ${when(copy)}`,
            )}
            title={t("Eliminar", "Delete")}
            onclick={() => storage.requestRemoval(id, copy, when(copy))}
            ><Icon name="trash" size={16} /></button
          >
        </li>
      {:else}
        <li class="muted">
          {value.saves
            ? t(
                "Todavía no hay copias de este título.",
                "This title has no copies yet.",
              )
            : t(
                "Este título todavía no ha guardado ninguna partida.",
                "This title has not saved anything yet.",
              )}
        </li>
      {/each}
    </ul>
  </div>
</Dialog>

<style>
  .space {
    display: flex;
    flex-direction: column;
    max-height: 76vh;
    padding: 1.4rem 1.5rem 1.5rem;
  }
  header {
    display: flex;
    align-items: center;
    gap: 1rem;
    margin-bottom: 1.3rem;
  }
  header > div:not(:global(.artwork)) {
    flex: 1;
    min-width: 0;
  }
  header :global(.artwork) {
    width: 3.4rem;
    flex-shrink: 0;
    border-radius: 0.55rem;
  }
  header h2 {
    overflow-wrap: anywhere;
  }
  header p {
    margin-top: 0.2rem;
  }
  header .icon-button {
    align-self: flex-start;
  }
  .parts {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(8rem, 1fr));
    gap: 0.6rem;
    margin-bottom: 1.5rem;
  }
  .parts > div {
    display: grid;
    grid-template-columns: 1fr auto;
    align-items: center;
    gap: 0.15rem 0.4rem;
    padding: 0.75rem 0.5rem 0.65rem 0.9rem;
    border-radius: 0.65rem;
    background: var(--field);
    box-shadow: inset 0 3px 0 var(--part);
  }
  .parts dt {
    grid-column: 1 / -1;
    color: var(--text-2);
    font-size: 0.9rem;
  }
  .parts dd {
    font-family: var(--font-display);
    font-size: 1.12rem;
    font-weight: 620;
    white-space: nowrap;
  }
  .parts .link:disabled {
    opacity: 0;
  }
  ul {
    min-height: 0;
    margin: 0;
    padding: 0;
    overflow: hidden auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-height: 3.5rem;
    padding: 0.5rem 0.2rem;
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  li > div {
    flex: 1;
    min-width: 0;
  }
  li strong {
    font-weight: 600;
  }
  li small {
    display: block;
    margin-top: 0.15rem;
    color: var(--text-2);
  }
</style>
