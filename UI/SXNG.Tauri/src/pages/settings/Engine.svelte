<script lang="ts">
  import EngineFields from "../../components/EngineFields.svelte";
  import Icon from "../../components/Icon.svelte";
  import PresetBar from "../../components/PresetBar.svelte";
  import { date } from "../../format";
  import type { IconName } from "../../icons";
  import { enginePresets } from "../../presets.svelte";
  import { app } from "../../store.svelte";
  import { computer } from "../../system.svelte";
  const t = app.t;
  const planned: [IconName, string, string, string, string][] = [
    [
      "graphics",
      "Gráficos",
      "Graphics",
      "Perfil de consola, resolución interna, escalado, texturas y trazado de rayos",
      "Console profile, internal resolution, scaling, textures and ray tracing",
    ],
    [
      "display",
      "Pantalla",
      "Display",
      "Monitor, modo de ventana, límite de FPS, sincronización y HDR",
      "Monitor, window mode, FPS limit, synchronization and HDR",
    ],
    [
      "speaker",
      "Audio",
      "Audio",
      "Dispositivo, canales, volumen y latencia",
      "Output device, channels, volume and latency",
    ],
    [
      "bug",
      "Diagnóstico",
      "Diagnostics",
      "Registro, captura de fallos, métricas y menú F10",
      "Logging, crash capture, metrics and the F10 menu",
    ],
  ];
  let runner = $derived(computer.info?.runner);
  let ready = $derived(runner?.available ?? app.runner);
  $effect(() => {
    if (!computer.info) void computer.load();
  });
</script>

<div class={["panel engine", { missing: !ready }]}>
  <span class="badge"
    ><Icon name={ready ? "engine" : "warning"} size={24} tone="duotone" /></span
  >
  <div>
    <strong
      >{ready
        ? t("Motor instalado", "Engine installed")
        : t("Falta el motor", "The engine is missing")}</strong
    >
    <small
      >{#if !ready}{t(
          "Coloca sxng-runner.exe junto al launcher para poder iniciar títulos.",
          "Place sxng-runner.exe next to the launcher to start titles.",
        )}{:else if runner?.modifiedAt}{t("Compilado el", "Built on")}
        {date(runner.modifiedAt)}{:else}SXNG {app.version}{/if}</small
    >
  </div>
  <button class="button ghost" onclick={() => app.open("system")}
    ><Icon name="system" size={16} />{t("Ver el equipo", "View this PC")}</button
  >
</div>

<h3 class="group">{t("Perfil del motor", "Engine profile")}</h3>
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
<ul>
  {#each planned as [icon, es, en, detail, english] (en)}
    <li>
      <Icon name={icon} size={22} />
      <div>
        <strong>{t(es, en)}</strong>
        <small>{t(detail, english)}</small>
      </div>
    </li>
  {/each}
</ul>

<style>
  .engine {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.9rem 1.1rem;
    padding: 1rem 1.2rem;
  }
  .engine > div {
    flex: 1 1 14rem;
    min-width: 0;
  }
  .badge {
    display: grid;
    place-items: center;
    width: 2.9rem;
    height: 2.9rem;
    border-radius: 0.7rem;
    background: color-mix(in srgb, var(--good) 15%, transparent);
    color: var(--good);
  }
  .missing .badge {
    background: color-mix(in srgb, var(--warn) 15%, transparent);
    color: var(--warn);
  }
  strong {
    font-weight: 600;
  }
  small {
    display: block;
    margin-top: 0.2rem;
    color: var(--text-2);
    line-height: 1.5;
  }
  ul {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(20rem, 1fr));
    gap: 0.7rem;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    gap: 0.9rem;
    padding: 1rem 1.1rem;
    border: 1px dashed var(--line-2);
    border-radius: 0.85rem;
  }
  li > :global(svg) {
    margin-top: 0.1rem;
    color: var(--text-3);
  }
</style>
