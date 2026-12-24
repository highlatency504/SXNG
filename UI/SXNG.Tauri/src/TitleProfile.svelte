<script lang="ts">
  import { onMount } from "svelte";
  import Icon from "./Icon.svelte";
  import { api } from "./bridge";
  import type {
    CacheMode,
    EffectiveProfile,
    Game,
    TitleProfile,
  } from "./types";
  let {
    game,
    language,
    runnerAvailable,
    sessionActive,
    onBack,
  }: {
    game: Game;
    language: "es" | "en";
    runnerAvailable: boolean;
    sessionActive: boolean;
    onBack: () => void;
  } = $props();

  type Pair = [string, string];
  type Section = { id: string; label: Pair; fields?: Pair[] };
  const sections: Section[] = [
    { id: "session", label: ["Sesión", "Session"] },
    {
      id: "graphics",
      label: ["Gráficos", "Graphics"],
      fields: [
        [
          "Perfil Xbox Series S / X y adaptador D3D12",
          "Xbox Series S / X profile and D3D12 adapter",
        ],
        [
          "Objetivo gráfico y de rendimiento PS5 Pro",
          "PS5 Pro-class graphics and performance target",
        ],
        [
          "Resolución interna, escalado y antialiasing",
          "Internal resolution, scaling and antialiasing",
        ],
        [
          "Calidad de texturas, filtrado y nivel de detalle",
          "Texture quality, filtering and level of detail",
        ],
        ["Ray tracing y efectos gráficos", "Ray tracing and graphics effects"],
        [
          "Compilación y caché de shaders",
          "Shader compilation and pipeline caching",
        ],
      ],
    },
    {
      id: "display",
      label: ["Pantalla", "Display"],
      fields: [
        [
          "Monitor, modo de ventana y relación de aspecto",
          "Monitor, window mode and aspect ratio",
        ],
        [
          "Límite de FPS, sincronización y ritmo de fotogramas",
          "FPS limit, synchronization and frame pacing",
        ],
        ["HDR y espacio de color", "HDR and color space"],
      ],
    },
    {
      id: "input",
      label: ["Controles", "Input"],
      fields: [
        [
          "Asignación de mandos, teclado y ratón",
          "Controller, keyboard and mouse mapping",
        ],
        [
          "Sensibilidad, zonas muertas y curvas",
          "Sensitivity, deadzones and response curves",
        ],
        [
          "Vibración, gatillos y accesos al overlay",
          "Vibration, triggers and overlay shortcuts",
        ],
      ],
    },
    {
      id: "audio",
      label: ["Audio", "Audio"],
      fields: [
        [
          "Dispositivo, canales y volumen",
          "Output device, channels and volume",
        ],
        [
          "Búfer, latencia y sincronización",
          "Buffer, latency and synchronization",
        ],
      ],
    },
    {
      id: "performance",
      label: ["Rendimiento", "Performance"],
      fields: [
        ["Presupuesto de memoria y residencia", "Memory budget and residency"],
        [
          "Cómputo asíncrono y trabajos de compilación",
          "Async compute and compilation workers",
        ],
        [
          "Streaming y presupuesto de almacenamiento",
          "Streaming and storage budget",
        ],
      ],
    },
    { id: "storage", label: ["Datos y caché", "Data and cache"] },
    {
      id: "diagnostics",
      label: ["Diagnóstico", "Diagnostics"],
      fields: [
        [
          "Nivel de registro y captura de fallos",
          "Logging level and crash capture",
        ],
        ["Métricas, overlay F10 y trazas", "Metrics, F10 overlay and traces"],
      ],
    },
  ];
  let section = $state("session");
  let saved = $state<TitleProfile>({ cacheMode: null, sessionTimeoutMs: null });
  let cacheMode = $state<CacheMode | null>(null);
  let timeout = $state("");
  let ready = $state(false);
  let busy = $state(false);
  let message = $state("");
  let error = $state("");
  let effective = $state<EffectiveProfile | null>(null);
  const t = (es: string, en: string) => (language === "es" ? es : en);
  const local = (pair: Pair) => t(...pair);
  let selected = $derived(sections.find((item) => item.id === section));
  let timeoutValue = $derived(timeout.trim() === "" ? null : Number(timeout));
  let valid = $derived(
    timeoutValue === null ||
      (/^\d+$/.test(timeout.trim()) &&
        Number.isInteger(timeoutValue) &&
        timeoutValue >= 1000 &&
        timeoutValue <= 600000),
  );
  let changed = $derived(
    cacheMode !== saved.cacheMode || timeoutValue !== saved.sessionTimeoutMs,
  );
  function setProfile(profile: TitleProfile) {
    saved = profile;
    cacheMode = profile.cacheMode;
    timeout =
      profile.sessionTimeoutMs === null ? "" : String(profile.sessionTimeoutMs);
  }
  async function load() {
    try {
      setProfile(await api.profile(game.Id));
      ready = true;
    } catch (reason) {
      error = String(reason);
    }
  }
  onMount(() => {
    void load();
  });
  async function save() {
    if (!valid || busy) return;
    busy = true;
    error = "";
    message = "";
    effective = null;
    try {
      setProfile(
        await api.saveProfile(game.Id, {
          cacheMode,
          sessionTimeoutMs: timeoutValue,
        }),
      );
      message = t(
        "Perfil guardado para esta instalación.",
        "Profile saved for this installation.",
      );
    } catch (reason) {
      error = String(reason);
    } finally {
      busy = false;
    }
  }
  async function resolve() {
    busy = true;
    error = "";
    message = "";
    try {
      effective = await api.resolveProfile(game.Id);
    } catch (reason) {
      error = String(reason);
    } finally {
      busy = false;
    }
  }
  function originLabel(origin: string) {
    return (
      (
        {
          default: t("Predeterminado", "Default"),
          installation: t("Instalación", "Installation"),
          commandLine: t("Perfil del título", "Title profile"),
        } as Record<string, string>
      )[origin] ?? origin
    );
  }
  function cacheLabel(mode: CacheMode) {
    return {
      readWrite: t("Lectura y escritura", "Read and write"),
      readOnly: t("Solo lectura", "Read only"),
      off: t("Desactivada", "Off"),
    }[mode];
  }
</script>

<div class="profile-toolbar">
  <button class="button subtle" onclick={onBack}
    ><span class="back-icon"><Icon name="chevron" /></span>{t(
      "Biblioteca",
      "Library",
    )}</button
  >
  <div class="actions">
    <button
      class="button subtle"
      disabled={!ready ||
        busy ||
        (!changed &&
          saved.cacheMode === null &&
          saved.sessionTimeoutMs === null)}
      onclick={() => {
        cacheMode = null;
        timeout = "";
        effective = null;
      }}>{t("Heredar todo", "Inherit all")}</button
    >
    <button
      class="button primary"
      disabled={!ready || busy || !changed || !valid}
      onclick={save}
      ><Icon name="check" />{t("Guardar perfil", "Save profile")}</button
    >
  </div>
</div>
{#if error}<div class="message error" role="alert">{error}</div>{/if}
{#if message}<div class="message" role="status">{message}</div>{/if}
<div class="profile-layout">
  <nav
    class="panel profile-nav"
    aria-label={t("Categorías del título", "Title categories")}
  >
    {#each sections as item}
      <button
        class={["nav-item", { current: section === item.id }]}
        aria-current={section === item.id ? "page" : undefined}
        onclick={() => (section = item.id)}
        ><span>{local(item.label)}</span>{#if item.fields}<span
            class="profile-pending-dot"
          ></span>{/if}</button
      >
    {/each}
  </nav>
  <div class="profile-content">
    <section class="panel settings-panel">
      <div class="section-title">
        <h2>{selected ? local(selected.label) : ""}</h2>
        <span class="profile-tag"
          >{selected?.fields
            ? t("Pendiente", "Pending")
            : t("Disponible", "Available")}</span
        >
      </div>
      {#if section === "session"}
        <p class="muted">
          {t(
            "Los ajustes se aplican al iniciar una nueva sesión de esta instalación.",
            "Settings apply when a new session starts for this installation.",
          )}
        </p>
        <div class="setting-row">
          <div>
            <strong
              >{t("Límite de sesión (ms)", "Session deadline (ms)")}</strong
            ><small
              >{t(
                "Vacío para heredar. Entre 1000 y 600000 ms.",
                "Leave blank to inherit. Between 1000 and 600000 ms.",
              )}</small
            >
          </div>
          <input
            class="profile-number"
            type="text"
            inputmode="numeric"
            placeholder={t("Heredar", "Inherit")}
            aria-label={t("Límite de sesión", "Session deadline")}
            aria-invalid={!valid}
            bind:value={timeout}
            disabled={!ready || busy}
          />
        </div>
      {:else if section === "storage"}
        <p class="muted">
          {t(
            "Cada instalación mantiene sus datos y caché con una identidad independiente.",
            "Each installation maintains independently identified data and cache.",
          )}
        </p>
        <div class="setting-row">
          <div>
            <strong>{t("Caché de conversiones", "Conversion cache")}</strong
            ><small
              >{t(
                "Define cómo puede utilizarse la caché del motor.",
                "Controls how the engine conversion cache may be used.",
              )}</small
            >
          </div>
          <select
            aria-label={t("Caché de conversiones", "Conversion cache")}
            bind:value={cacheMode}
            disabled={!ready || busy}
            ><option value={null}>{t("Heredar", "Inherit")}</option><option
              value="readWrite">{cacheLabel("readWrite")}</option
            ><option value="readOnly">{cacheLabel("readOnly")}</option><option
              value="off">{cacheLabel("off")}</option
            ></select
          >
        </div>
      {:else if selected?.fields}
        <p class="muted">
          {t(
            "Opciones previstas para integrar con el motor.",
            "Settings planned for engine integration.",
          )}
        </p>
        {#each selected.fields as field}
          <div class="setting-row">
            <strong>{local(field)}</strong><span class="phase"
              >{t("Pendiente", "Pending")}</span
            >
          </div>
        {/each}
      {/if}
    </section>
    <section class="panel settings-panel">
      <div class="section-title">
        <h2>{t("Configuración efectiva", "Effective configuration")}</h2>
        <button
          class="button subtle"
          disabled={!ready ||
            busy ||
            changed ||
            sessionActive ||
            !runnerAvailable}
          onclick={resolve}
          >{t("Resolver", "Resolve")}<Icon name="chevron" size={15} /></button
        >
      </div>
      <p class="muted">
        {t(
          "Consulta los valores que el runner resolverá al preparar esta instalación. Puede crear su espacio de datos.",
          "Check the values the runner resolves while preparing this installation. It may create its data space.",
        )}
      </p>
      {#if effective}
        <div class="setting-row">
          <div>
            <strong>{t("Caché", "Cache")}</strong><small
              >{originLabel(effective.cacheMode.origin)}{effective.cacheMode
                .fallback
                ? " · " + effective.cacheMode.fallback
                : ""}</small
            >
          </div>
          <strong>{cacheLabel(effective.cacheMode.value)}</strong>
        </div>
        <div class="setting-row">
          <div>
            <strong>{t("Límite de sesión", "Session deadline")}</strong><small
              >{originLabel(effective.sessionTimeoutMs.origin)}{effective
                .sessionTimeoutMs.fallback
                ? " · " + effective.sessionTimeoutMs.fallback
                : ""}</small
            >
          </div>
          <strong>{effective.sessionTimeoutMs.value} ms</strong>
        </div>
      {/if}
    </section>
  </div>
</div>
