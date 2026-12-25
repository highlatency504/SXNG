<script lang="ts">
  import { app } from "../store.svelte";
  import { api } from "../bridge";
  import Icon from "../components/Icon.svelte";
  import type { Game, Inspection } from "../types";
  let { game }: { game: Game } = $props();
  const t = app.t;
  let inspection = $state.raw<Inspection | null>(null);
  let failure = $state("");
  let pending = $state(false);

  async function inspect() {
    pending = true;
    failure = "";
    try {
      inspection = await api.inspect(game.Id);
    } catch (reason) {
      failure = String(reason);
    } finally {
      pending = false;
    }
  }
  $effect(() => {
    if (app.runner && !app.unavailable.has(game.Id)) void inspect();
  });
</script>

{#if !app.runner || app.unavailable.has(game.Id)}
  <p class="muted">{app.blocked(game)}</p>
{:else if failure}
  <section class="panel failure">
    <h2>
      {t("No se pudo leer el ejecutable", "The executable could not be read")}
    </h2>
    <p>{app.describe(failure)}</p>
    {#if app.describe(failure) !== failure}
      <p class="selectable muted">{failure}</p>
    {/if}
    <button class="button ghost" disabled={pending} onclick={inspect}
      ><Icon name="refresh" size={16} />{t("Reintentar", "Retry")}</button
    >
  </section>
{:else if inspection}
  <dl class="figures">
    <div>
      <dt>{t("Arquitectura", "Architecture")}</dt>
      <dd>{inspection.architecture}</dd>
    </div>
    <div>
      <dt>{t("Secciones", "Sections")}</dt>
      <dd>{inspection.sections.length}</dd>
    </div>
    <div>
      <dt>{t("Punto de entrada", "Entry point")}</dt>
      <dd>0x{inspection.entryPointRva.toString(16).toUpperCase()}</dd>
    </div>
    <div>
      <dt>TLS</dt>
      <dd>{inspection.hasTls ? t("Sí", "Yes") : "No"}</dd>
    </div>
  </dl>
  <section class="panel">
    <h2>
      {t("Módulos importados", "Imported modules")}
      <span class="muted">{inspection.imports.length}</span>
    </h2>
    <ul class="selectable">
      {#each inspection.imports as module (module)}<li>{module}</li>
      {:else}<li class="muted">{t("Ninguno", "None")}</li>{/each}
    </ul>
    <p class="muted">
      {t(
        "Lectura estática del archivo. No indica si el título es compatible.",
        "Static reading of the file. It does not tell whether the title is compatible.",
      )}
    </p>
  </section>
{:else}
  <p class="muted" role="status">
    {t("Leyendo el ejecutable…", "Reading the executable…")}
  </p>
{/if}

<style>
  .figures {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    margin-bottom: 1.1rem;
    border: 1px solid var(--line);
    border-radius: 0.95rem;
    background: var(--ink-2);
  }
  .figures > div {
    padding: 1.2rem 1.5rem;
  }
  .figures > div + div {
    border-left: 1px solid var(--line);
  }
  dt {
    color: var(--text-2);
    font-size: 0.88rem;
  }
  dd {
    margin-top: 0.25rem;
    font-size: 1.5rem;
    font-weight: 650;
    overflow-wrap: anywhere;
  }
  ul {
    columns: 15rem auto;
    margin: 1rem 0;
    padding: 0;
    list-style: none;
  }
  li {
    padding: 0.32rem 0;
    overflow-wrap: anywhere;
  }
  .panel > .muted {
    font-size: 0.9rem;
  }
  .failure p {
    margin: 0.7rem 0 1.2rem;
    overflow-wrap: anywhere;
  }
  @container page (max-width: 57rem) {
    .figures {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    .figures > div:nth-child(3) {
      border-left: 0;
    }
    .figures > div:nth-child(n + 3) {
      border-top: 1px solid var(--line);
    }
  }
</style>
