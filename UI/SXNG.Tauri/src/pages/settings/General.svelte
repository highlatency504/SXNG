<script lang="ts">
  import Setting from "../../components/Setting.svelte";
  import Toggle from "../../components/Toggle.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
</script>

<div class="panel">
  <Setting label={t("Idioma", "Language")}>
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
  </Setting>
</div>

<h3 class="group">{t("Al abrir SXNG", "When SXNG opens")}</h3>
<div class="panel">
  <Setting label={t("Empezar en", "Start on")}>
    <select
      aria-label={t("Empezar en", "Start on")}
      value={app.preferences.StartupPage}
      onchange={(event) =>
        void app.save({
          StartupPage: event.currentTarget.value === "1" ? 1 : 0,
        })}
      ><option value={0}>{t("Inicio", "Home")}</option><option value={1}
        >{t("Biblioteca", "Library")}</option
      ></select
    >
  </Setting>
  <Toggle
    label={t("Abrir maximizado", "Open maximized")}
    help={t(
      "Se aplica la próxima vez que abras SXNG.",
      "Applies the next time you open SXNG.",
    )}
    checked={app.preferences.StartMaximized}
    onchange={(StartMaximized) => void app.save({ StartMaximized })}
  />
</div>

<h3 class="group">{t("Al jugar", "While playing")}</h3>
<div class="panel">
  <Toggle
    label={t("Minimizar SXNG", "Minimize SXNG")}
    help={t(
      "La ventana vuelve cuando termina la sesión.",
      "The window returns when the session ends.",
    )}
    checked={app.preferences.MinimizeOnLaunch}
    onchange={(MinimizeOnLaunch) => void app.save({ MinimizeOnLaunch })}
  />
</div>
