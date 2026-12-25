<script lang="ts">
  import { api } from "../../bridge";
  import Icon from "../../components/Icon.svelte";
  import Licenses from "../../components/Licenses.svelte";
  import Setting from "../../components/Setting.svelte";
  import Wordmark from "../../components/Wordmark.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
  let licenses = $state(false);
</script>

<div class="panel">
  <div class="identity">
    <div class="mark"><Wordmark /></div>
    <p class="selectable">{t("Versión", "Version")} {app.version}</p>
  </div>
  <Setting
    label={t("Código abierto", "Open source")}
    help={t(
      "Licencia MIT. El código y las incidencias están en GitHub.",
      "MIT license. Code and issues live on GitHub.",
    )}
  >
    <button
      class="button ghost"
      disabled={app.busy}
      onclick={() => void app.task(() => api.project())}
      ><Icon name="external" size={16} />GitHub</button
    >
  </Setting>
  <Setting
    label={t("Componentes de terceros", "Third-party components")}
    help="Saira, Archivo, Phosphor Icons, Svelte, Tauri"
  >
    <button class="button ghost" onclick={() => (licenses = true)}
      >{t("Ver licencias", "View licenses")}</button
    >
  </Setting>
  <Setting
    label={t("Equipo y motor", "Computer and engine")}
    help={t(
      "Gráfica, memoria y estado del motor, listos para copiar en una incidencia.",
      "Graphics, memory and engine state, ready to copy into an issue.",
    )}
  >
    <button class="button ghost" onclick={() => app.open("system")}
      >{t("Abrir Sistema", "Open System")}</button
    >
  </Setting>
</div>

{#if licenses}<Licenses onclose={() => (licenses = false)} />{/if}

<style>
  .identity {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    padding: 1.6rem 0;
    border-bottom: 1px solid var(--line);
    color: var(--text-2);
  }
  .mark {
    zoom: 1.6;
  }
</style>
