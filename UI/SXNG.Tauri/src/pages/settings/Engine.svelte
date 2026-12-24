<script lang="ts">
  import EngineFields from "../../components/EngineFields.svelte";
  import PresetBar from "../../components/PresetBar.svelte";
  import { enginePresets } from "../../presets.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
  const planned: [string, string, string, string][] = [
    [
      "Gráficos",
      "Graphics",
      "Perfil de consola, resolución interna, escalado, texturas y trazado de rayos",
      "Console profile, internal resolution, scaling, textures and ray tracing",
    ],
    [
      "Pantalla",
      "Display",
      "Monitor, modo de ventana, límite de FPS, sincronización y HDR",
      "Monitor, window mode, FPS limit, synchronization and HDR",
    ],
    [
      "Audio",
      "Audio",
      "Dispositivo, canales, volumen y latencia",
      "Output device, channels, volume and latency",
    ],
    [
      "Diagnóstico",
      "Diagnostics",
      "Registro, captura de fallos, métricas y menú F10",
      "Logging, crash capture, metrics and the F10 menu",
    ],
  ];
</script>

<PresetBar library={enginePresets} />

<div class="panel">
  <EngineFields
    value={enginePresets.current?.settings ?? null}
    onchange={(change) => enginePresets.edit(change)}
  />
</div>

<h3 class="group">{t("En desarrollo", "In development")}</h3>
<p class="muted">
  {t(
    "Se podrán ajustar aquí cuando el motor los admita.",
    "Adjustable here once the engine supports them.",
  )}
</p>
<dl>
  {#each planned as [es, en, detail, english] (en)}
    <div>
      <dt>{t(es, en)}</dt>
      <dd>{t(detail, english)}</dd>
    </div>
  {/each}
</dl>

<style>
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(18rem, 1fr));
    gap: 1.2rem 2.4rem;
  }
  dt {
    font-weight: 600;
  }
  dd {
    margin-top: 0.25rem;
    color: var(--text-2);
    line-height: 1.5;
    font-size: 0.92rem;
  }
</style>
