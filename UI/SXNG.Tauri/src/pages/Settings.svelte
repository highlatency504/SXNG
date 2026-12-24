<script lang="ts">
  import { app } from "../store.svelte";
  import { api } from "../bridge";
  import Icon from "../components/Icon.svelte";
  import Licenses from "../components/Licenses.svelte";
  import Switch from "../components/Switch.svelte";
  const t = app.t;
  let licenses = $state(false);
  let shortcuts = $derived<[string[], string][]>([
    [["Ctrl", "K"], t("Buscar títulos y acciones", "Search titles and actions")],
    [["Ctrl", "1–5"], t("Cambiar de sección", "Change section")],
    [["Alt", "←"], t("Volver", "Go back")],
    [["F11"], t("Pantalla completa", "Full screen")],
  ]);
</script>

<header class="page-header"><h1>{t("Ajustes", "Settings")}</h1></header>

<div class="groups">
  <section>
    <h2>{t("General", "General")}</h2>
    <div class="panel">
      <div class="row">
        <strong>{t("Idioma", "Language")}</strong>
        <select
          aria-label={t("Idioma", "Language")}
          value={app.preferences.Language}
          onchange={(event) =>
            void app.save({
              Language: event.currentTarget.value === "en" ? "en" : "es",
            })}
          ><option value="es">Español</option><option value="en">English</option
          ></select
        >
      </div>
      <div class="row">
        <strong>{t("Abrir SXNG en", "Open SXNG on")}</strong>
        <select
          aria-label={t("Abrir SXNG en", "Open SXNG on")}
          value={app.preferences.StartupPage}
          onchange={(event) =>
            void app.save({
              StartupPage: event.currentTarget.value === "1" ? 1 : 0,
            })}
          ><option value={0}>{t("Inicio", "Home")}</option><option value={1}
            >{t("Biblioteca", "Library")}</option
          ></select
        >
      </div>
      <div class="row">
        <div>
          <strong>{t("Abrir maximizado", "Open maximized")}</strong>
          <small
            >{t(
              "Se aplica la próxima vez que abras SXNG.",
              "Applies the next time you open SXNG.",
            )}</small
          >
        </div>
        <Switch
          label={t("Abrir maximizado", "Open maximized")}
          checked={app.preferences.StartMaximized}
          onchange={(value) => void app.save({ StartMaximized: value })}
        />
      </div>
    </div>
  </section>

  <section>
    <h2>{t("Apariencia", "Appearance")}</h2>
    <div class="panel">
      <div class="row">
        <strong>{t("Tema", "Theme")}</strong>
        <div
          class="segmented"
          role="group"
          aria-label={t("Tema", "Theme")}
        >
          <button
            aria-pressed={app.preferences.UseGlass}
            onclick={() => void app.save({ UseGlass: true })}
            >Glass</button
          >
          <button
            aria-pressed={!app.preferences.UseGlass}
            onclick={() => void app.save({ UseGlass: false })}
            >{t("Grafito", "Graphite")}</button
          >
        </div>
      </div>
      <div class="row">
        <strong>{t("Animaciones", "Animations")}</strong>
        <Switch
          label={t("Animaciones", "Animations")}
          checked={app.preferences.Animations}
          onchange={(value) => void app.save({ Animations: value })}
        />
      </div>
    </div>
  </section>

  <section>
    <h2>{t("Mando", "Controller")}</h2>
    <div class="panel">
      <div class="row">
        <div>
          <strong
            >{t(
              "Entrar en modo mando al conectarlo",
              "Enter controller mode when connected",
            )}</strong
          >
          <small
            >{t(
              "Pantalla completa, textos más grandes y ayuda de botones. El mando también funciona en la ventana normal.",
              "Full screen, larger text and button hints. The controller also works in the regular window.",
            )}</small
          >
        </div>
        <Switch
          label={t(
            "Entrar en modo mando al conectarlo",
            "Enter controller mode when connected",
          )}
          checked={app.preferences.ControllerOnConnect}
          onchange={(value) => void app.save({ ControllerOnConnect: value })}
        />
      </div>
    </div>
  </section>

  <section>
    <h2>{t("Teclado", "Keyboard")}</h2>
    <div class="panel">
      {#each shortcuts as [keys, label] (label)}
        <div class="row compact">
          <span>{label}</span>
          <span class="keys"
            >{#each keys as key (key)}<kbd>{key}</kbd>{/each}</span
          >
        </div>
      {/each}
    </div>
  </section>

  <section>
    <h2>{t("Datos y proyecto", "Data and project")}</h2>
    <div class="panel">
      <div class="row">
        <div>
          <strong>{t("Carpeta de datos", "Data folder")}</strong>
          <small class="selectable">{app.dataDirectory}</small>
        </div>
        <button
          class="button ghost"
          disabled={app.busy}
          onclick={() => app.openFolder("data")}
          ><Icon name="folder" size={16} />{t("Abrir", "Open")}</button
        >
      </div>
      <div class="row">
        <div>
          <strong>SXNG {app.version}</strong>
          <small
            >{t(
              "Código abierto con licencia MIT",
              "Open source under the MIT license",
            )}</small
          >
        </div>
        <div class="actions">
          <button class="button ghost" onclick={() => (licenses = true)}
            >{t("Licencias", "Licenses")}</button
          >
          <button
            class="button ghost"
            disabled={app.busy}
            onclick={() => void app.task(() => api.project())}
            ><Icon name="external" size={16} />GitHub</button
          >
        </div>
      </div>
    </div>
  </section>
</div>

{#if licenses}<Licenses onclose={() => (licenses = false)} />{/if}

<style>
  .groups {
    display: grid;
    gap: 1.8rem;
  }
  section {
    display: grid;
    grid-template-columns: 14rem minmax(0, 1fr);
    gap: 1.5rem;
    align-items: start;
  }
  h2 {
    padding-top: 1.4rem;
    font-size: 1.12rem;
  }
  .panel {
    padding-block: 0.3rem;
  }
  .compact {
    min-height: 3rem;
    padding-block: 0.4rem;
  }
  .keys {
    display: flex;
    gap: 0.35rem;
  }
  small.selectable {
    overflow-wrap: anywhere;
  }
  @media (max-width: 1020px) {
    section {
      grid-template-columns: minmax(0, 1fr);
      gap: 0.8rem;
    }
    h2 {
      padding-top: 0;
    }
  }
</style>
