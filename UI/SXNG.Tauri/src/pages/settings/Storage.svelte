<script lang="ts">
  import { anchor } from "../../anchor";
  import Artwork from "../../components/Artwork.svelte";
  import Icon from "../../components/Icon.svelte";
  import Preference from "../../components/Preference.svelte";
  import UsageBar from "../../components/UsageBar.svelte";
  import { bytes, relativeDay } from "../../format";
  import { STORAGE_PARTS, sizes, storage, sum } from "../../storage.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
  let running = $derived(app.active?.id);
  $effect(() => {
    void running;
    void app.games;
    void storage.load();
  });
  let total = $derived(sum(storage.total));
  let titles = $derived(
    (storage.usage?.installations ?? [])
      .map((usage) => {
        const value = sizes(usage);
        return {
          id: usage.id,
          title: storage.title(usage.id),
          copies: usage.backups,
          value,
          total: sum(value),
        };
      })
      .sort((first, second) => second.total - first.total),
  );
  let largest = $derived(Math.max(1, ...titles.map((title) => title.total)));
  function copies(title: (typeof titles)[number]) {
    const { length } = title.copies;
    if (!title.value.saves && !length)
      return t("Sin partidas guardadas", "No saves");
    if (!length) return t("Sin copias", "No copies");
    const last = relativeDay(title.copies[0].createdAt);
    return length === 1
      ? t(`1 copia, ${last}`, `1 copy, ${last}`)
      : t(`${length} copias, la última ${last}`, `${length} copies, last ${last}`);
  }
</script>

{#if storage.failure}<div class="notice" role="alert">
    <Icon name="warning" /><span class="selectable">{storage.failure}</span>
    <button class="button ghost" onclick={() => storage.load()}
      >{t("Reintentar", "Retry")}</button
    >
  </div>{/if}

<div class="panel usage" {@attach anchor("storageUsage")}>
  <header>
    <p>
      <strong>{storage.usage ? bytes(total) : "—"}</strong>
      <span class="muted">{t("en datos de SXNG", "of SXNG data")}</span>
    </p>
    {#if storage.usage?.freeBytes && storage.usage.totalBytes}<p class="muted">
        {t(
          `${bytes(storage.usage.freeBytes)} libres de ${bytes(storage.usage.totalBytes)}`,
          `${bytes(storage.usage.freeBytes)} free of ${bytes(storage.usage.totalBytes)}`,
        )}
      </p>{/if}
  </header>
  <UsageBar value={storage.total} />
  <dl>
    {#each STORAGE_PARTS as [part, es, en] (part)}
      <div style:--part={`var(--part-${part})`}>
        <dt>{t(es, en)}</dt>
        <dd>{bytes(storage.total[part])}</dd>
      </div>
    {/each}
  </dl>
  <div class="actions">
    <button
      class="button ghost"
      disabled={app.busy || !storage.total.cache}
      onclick={() => storage.requestClear("cache")}
      ><Icon name="trash" size={16} />{t(
        "Vaciar la caché",
        "Clear the cache",
      )}</button
    >
    <button
      class="button ghost"
      disabled={app.busy || !storage.total.logs}
      onclick={() => storage.requestClear("logs")}
      ><Icon name="trash" size={16} />{t(
        "Borrar los registros",
        "Clear the logs",
      )}</button
    >
  </div>
</div>

<h3 class="group">{t("Partidas y datos por título", "Saves and data by title")}</h3>
<div class="panel titles" {@attach anchor("backups")}>
  {#each titles as title (title.id)}
    <button class="title" onclick={() => (app.space = title.id)}>
      <Artwork id={title.id} title={title.title} />
      <span class="name"
        ><strong>{title.title}</strong><small>{copies(title)}</small></span
      >
      <span class="share"
        ><UsageBar value={title.value} scale={largest} slim /></span
      >
      <span class="amount">{bytes(title.total)}</span>
      <Icon name="chevron" size={15} />
    </button>
  {:else}
    <p class="muted none">
      {storage.usage
        ? t(
            "Aquí aparecerán los datos de cada título después de su primera sesión.",
            "The data of each title appears here after its first session.",
          )
        : t("Calculando…", "Measuring…")}
    </p>
  {/each}
</div>

<h3 class="group">{t("Protección", "Protection")}</h3>
<div class="panel"><Preference id="backupBeforeSession" /></div>

<h3 class="group">{t("Datos de SXNG", "SXNG data")}</h3>
<div class="panel">
  <Preference id="dataFolder" help={app.dataDirectory}>
    <button
      class="button ghost"
      disabled={app.busy}
      onclick={() => app.openFolder("data")}
      ><Icon name="folder" size={16} />{t("Abrir", "Open")}</button
    >
  </Preference>
  <Preference id="history">
    <button
      class="button ghost"
      disabled={app.busy || !app.finished.length}
      onclick={() => app.requestHistoryClear()}
      ><Icon name="trash" size={16} />{t("Borrar", "Clear")}</button
    >
  </Preference>
</div>

<style>
  .usage {
    display: grid;
    gap: 1rem;
  }
  .usage header {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 0.3rem 1.5rem;
  }
  .usage strong {
    margin-right: 0.4rem;
    font-family: var(--font-display);
    font-size: 2rem;
    font-weight: 680;
    line-height: 1.1;
  }
  dl {
    display: flex;
    flex-wrap: wrap;
    gap: 0.5rem 2.2rem;
  }
  dl > div {
    display: grid;
    grid-template-columns: auto auto;
    align-items: baseline;
    column-gap: 0.55rem;
  }
  dt {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    color: var(--text-2);
  }
  dt::before {
    content: "";
    width: 0.7rem;
    height: 0.7rem;
    border-radius: 0.18rem;
    background: var(--part);
  }
  dd {
    font-weight: 600;
    font-variant-numeric: tabular-nums;
  }
  .panel.titles {
    padding: 0.5rem;
  }
  .title {
    display: grid;
    grid-template-columns: 2.7rem minmax(0, 1.2fr) minmax(5rem, 1fr) 5rem auto;
    align-items: center;
    gap: 1rem;
    width: 100%;
    padding: 0.55rem 0.9rem 0.55rem 0.55rem;
    border: 0;
    border-radius: 0.7rem;
    background: transparent;
    text-align: left;
  }
  .title:hover {
    background: var(--hover);
  }
  .title :global(.artwork) {
    border-radius: 0.45rem;
  }
  .name {
    min-width: 0;
  }
  .name strong,
  .name small {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .name strong {
    font-weight: 600;
  }
  .name small {
    margin-top: 0.1rem;
    color: var(--text-2);
  }
  .amount {
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    text-align: right;
    white-space: nowrap;
  }
  .none {
    padding: 1rem;
  }
  @container content (max-width: 38rem) {
    .title {
      grid-template-columns: 2.7rem minmax(0, 1fr) auto auto;
    }
    .share {
      display: none;
    }
  }
</style>
