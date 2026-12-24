<script lang="ts" module>
  import type { SystemInfo } from "../types";
  let cached = $state.raw<SystemInfo | null>(null);
</script>

<script lang="ts">
  import { app } from "../store.svelte";
  import { api } from "../bridge";
  import { bytes, date } from "../format";
  import type { IconName } from "../icons";
  import Icon from "../components/Icon.svelte";
  const t = app.t;
  let failure = $state("");
  let pending = $state(false);
  let adapters = $derived(
    (cached?.adapters ?? []).filter(
      (adapter, _, all) =>
        !adapter.software || all.every((entry) => entry.software),
    ),
  );
  let facts = $derived.by<{ icon: IconName; label: string; value: string; detail: string }[]>(
    () => {
      if (!cached) return [];
      const unknown = t("Sin datos", "No data");
      return [
        {
          icon: "system",
          label: t("Procesador", "Processor"),
          value: cached.processor ?? unknown,
          detail: t(
            `${cached.logicalProcessors} hilos`,
            `${cached.logicalProcessors} threads`,
          ),
        },
        {
          icon: "memory",
          label: t("Memoria", "Memory"),
          value: cached.memoryBytes ? bytes(cached.memoryBytes) : unknown,
          detail: cached.memoryAvailableBytes
            ? t(
                `${bytes(cached.memoryAvailableBytes)} disponibles`,
                `${bytes(cached.memoryAvailableBytes)} available`,
              )
            : "",
        },
        {
          icon: "disk",
          label: t("Unidad de datos", "Data drive"),
          value: cached.storageFreeBytes
            ? t(
                `${bytes(cached.storageFreeBytes)} libres`,
                `${bytes(cached.storageFreeBytes)} free`,
              )
            : unknown,
          detail: cached.storageTotalBytes
            ? t(
                `de ${bytes(cached.storageTotalBytes)}`,
                `of ${bytes(cached.storageTotalBytes)}`,
              )
            : "",
        },
        {
          icon: "display",
          label: "Windows",
          value: cached.windows ?? unknown,
          detail: "",
        },
      ];
    },
  );

  async function load() {
    pending = true;
    failure = "";
    try {
      cached = await api.system();
      app.runner = cached.runner.available;
    } catch (reason) {
      failure = app.describe(reason);
    } finally {
      pending = false;
    }
  }
  $effect(() => {
    void load();
  });
  async function copy() {
    if (!cached) return;
    const report = [
      `SXNG ${app.version}`,
      ...facts.map((fact) =>
        [`${fact.label}: ${fact.value}`, fact.detail].filter(Boolean).join(", "),
      ),
      ...adapters.map(
        (adapter) =>
          `GPU: ${adapter.name}, ${bytes(adapter.dedicatedMemoryBytes)}, driver ${adapter.driverVersion ?? "?"}, D3D12 ${adapter.featureLevel ?? "?"}`,
      ),
      `Runner: ${cached.runner.available ? "OK" : "missing"}`,
    ].join("\n");
    try {
      await navigator.clipboard.writeText(report);
      app.toast({
        tone: "success",
        text: t("Informe copiado", "Report copied"),
      });
    } catch (reason) {
      app.report(reason);
    }
  }
</script>

<header class="page-header">
  <h1>{t("Sistema", "System")}</h1>
  <div class="actions">
    <button class="button ghost" disabled={!cached} onclick={copy}
      ><Icon name="copy" size={16} />{t("Copiar informe", "Copy report")}</button
    >
    <button class="button ghost" disabled={pending} onclick={load}
      ><Icon name="refresh" size={16} />{t("Actualizar", "Refresh")}</button
    >
  </div>
</header>
{#if failure}<div class="notice" role="alert">
    <Icon name="warning" /><span class="selectable">{failure}</span>
  </div>{/if}

{#if cached}
  <section class={["panel engine", { offline: !cached.runner.available }]}>
    <Icon
      name={cached.runner.available ? "check" : "warning"}
      size={26}
    />
    <div>
      <h2>
        {cached.runner.available
          ? t("El motor está listo", "The engine is ready")
          : t("Falta el motor", "The engine is missing")}
      </h2>
      <p class="muted">
        {#if !cached.runner.available}{t(
            "Coloca sxng-runner.exe junto al launcher para poder iniciar títulos.",
            "Place sxng-runner.exe next to the launcher to start titles.",
          )}
        {:else if cached.runner.modifiedAt}{t(
            "Compilado el",
            "Built on",
          )} {date(cached.runner.modifiedAt)}{/if}
      </p>
      <p class="path selectable">{cached.runner.path}</p>
    </div>
  </section>

  {#each adapters as adapter, index (index)}
    <section class="panel adapter">
      <div>
        <span class="muted">{t("Tarjeta gráfica", "Graphics card")}</span>
        <h2>{adapter.name}</h2>
      </div>
      <dl>
        <div>
          <dt>{t("Memoria dedicada", "Dedicated memory")}</dt>
          <dd>{bytes(adapter.dedicatedMemoryBytes)}</dd>
        </div>
        <div>
          <dt>Direct3D 12</dt>
          <dd>
            {adapter.featureLevel?.replace("_", ".") ??
              t("No compatible", "Not supported")}
          </dd>
        </div>
        <div>
          <dt>{t("Controlador", "Driver")}</dt>
          <dd class="selectable">{adapter.driverVersion ?? "—"}</dd>
        </div>
      </dl>
    </section>
  {:else}
    <div class="notice">
      <Icon name="warning" /><span
        >{t(
          "No se ha detectado ninguna tarjeta gráfica.",
          "No graphics card was detected.",
        )}</span
      >
    </div>
  {/each}

  <dl class="facts">
    {#each facts as fact (fact.label)}
      <div class="panel">
        <dt><Icon name={fact.icon} />{fact.label}</dt>
        <dd>
          {fact.value}{#if fact.detail}<small>{fact.detail}</small>{/if}
        </dd>
      </div>
    {/each}
  </dl>
{:else if !failure}
  <p class="muted" role="status">
    {t("Leyendo el equipo…", "Reading this PC…")}
  </p>
{/if}

<style>
  .panel {
    margin-bottom: 1.1rem;
  }
  .engine {
    display: flex;
    gap: 1.1rem;
  }
  .engine > :global(svg) {
    color: var(--good);
  }
  .engine.offline > :global(svg) {
    color: var(--warn);
  }
  .engine > div {
    min-width: 0;
  }
  .engine p {
    margin-top: 0.4rem;
  }
  .path {
    color: var(--text-3);
    font-size: 0.9rem;
    overflow-wrap: anywhere;
  }
  .adapter {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: 1.2rem 3rem;
  }
  .adapter h2 {
    margin-top: 0.25rem;
    font-size: 1.6rem;
  }
  .adapter dl {
    display: flex;
    flex-wrap: wrap;
    gap: 1rem 2.6rem;
  }
  dt {
    color: var(--text-2);
    font-size: 0.9rem;
  }
  .adapter dd {
    margin-top: 0.2rem;
    font-size: 1.15rem;
    font-weight: 600;
  }
  .facts {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 1.1rem;
  }
  @container page (max-width: 103rem) {
    .facts {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
  }
  .facts .panel {
    margin: 0;
  }
  .facts dt {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .facts dd {
    margin-top: 0.6rem;
    font-size: 1.12rem;
    font-weight: 600;
  }
  .facts small {
    display: block;
    margin-top: 0.2rem;
    font-weight: 400;
    color: var(--text-2);
  }
</style>
