<script lang="ts">
  import { app } from "../store.svelte";
  import { api } from "../bridge";
  import Icon from "../components/Icon.svelte";
  import type {
    CacheMode,
    EffectiveProfile,
    EffectiveValue,
    Game,
    TitleProfile,
  } from "../types";
  let { game }: { game: Game } = $props();
  const t = app.t;
  const MIN_SECONDS = 1;
  const MAX_SECONDS = 600;
  let profile = $state.raw<TitleProfile | null>(null);
  let seconds = $state("");
  let effective = $state.raw<EffectiveProfile | null>(null);
  let failure = $state("");
  let saved = $state(false);
  let pending = $state(false);
  let milliseconds = $derived(
    seconds.trim() === ""
      ? null
      : Math.round(Number(seconds.replace(",", ".")) * 1000),
  );
  let valid = $derived(
    milliseconds === null ||
      (milliseconds >= MIN_SECONDS * 1000 &&
        milliseconds <= MAX_SECONDS * 1000),
  );
  let inherited = $derived(
    profile?.cacheMode === null && profile.sessionTimeoutMs === null,
  );
  const planned: [string, string, string, string][] = [
    [
      "Gráficos",
      "Graphics",
      "Perfil Series S, Series X o PS5 Pro, resolución interna, escalado, texturas y ray tracing",
      "Series S, Series X or PS5 Pro profile, internal resolution, scaling, textures and ray tracing",
    ],
    [
      "Pantalla",
      "Display",
      "Monitor, modo de ventana, límite de FPS, sincronización y HDR",
      "Monitor, window mode, FPS limit, synchronization and HDR",
    ],
    [
      "Controles",
      "Input",
      "Asignación de mando, teclado y ratón, sensibilidad y vibración",
      "Controller, keyboard and mouse mapping, sensitivity and vibration",
    ],
    [
      "Audio",
      "Audio",
      "Dispositivo, canales, volumen y latencia",
      "Output device, channels, volume and latency",
    ],
    [
      "Rendimiento",
      "Performance",
      "Memoria, cómputo asíncrono y streaming",
      "Memory, async compute and streaming",
    ],
    [
      "Diagnóstico",
      "Diagnostics",
      "Registro, captura de fallos, métricas y menú F10",
      "Logging, crash capture, metrics and the F10 menu",
    ],
  ];

  function apply(value: TitleProfile) {
    profile = value;
    seconds =
      value.sessionTimeoutMs === null
        ? ""
        : (value.sessionTimeoutMs / 1000).toLocaleString(
            app.preferences.Language,
            { maximumFractionDigits: 3, useGrouping: false },
          );
  }
  $effect(() => {
    api.profile(game.Id).then(apply, (reason) => (failure = String(reason)));
  });
  async function save(change: Partial<TitleProfile>) {
    if (!profile) return;
    const next = { ...profile, ...change };
    if (
      next.cacheMode === profile.cacheMode &&
      next.sessionTimeoutMs === profile.sessionTimeoutMs
    )
      return;
    failure = "";
    try {
      apply(await api.saveProfile(game.Id, next));
      effective = null;
      saved = true;
    } catch (reason) {
      apply(profile);
      failure = String(reason);
    }
  }
  function saveSeconds() {
    if (valid) void save({ sessionTimeoutMs: milliseconds });
  }
  async function resolve() {
    pending = true;
    failure = "";
    try {
      effective = await api.resolveProfile(game.Id);
    } catch (reason) {
      failure = String(reason);
    } finally {
      pending = false;
    }
  }
  function cacheLabel(mode: CacheMode) {
    return {
      readWrite: t("Lectura y escritura", "Read and write"),
      readOnly: t("Solo lectura", "Read only"),
      off: t("Desactivada", "Off"),
    }[mode];
  }
  function origin(value: EffectiveValue<unknown>) {
    const names: Record<string, string> = {
      default: t("Valor del motor", "Engine default"),
      installation: t("Ajustes de la instalación", "Installation settings"),
      commandLine: t("Perfil de este título", "This title's profile"),
    };
    return [names[value.origin] ?? value.origin, value.fallback]
      .filter(Boolean)
      .join(" · ");
  }
</script>

{#if failure}<div class="notice" role="alert">
    <Icon name="warning" /><span class="selectable">{failure}</span>
  </div>{/if}

<section class="panel">
  <div class="section-header">
    <h2>{t("Sesión y datos", "Session and data")}</h2>
    <div class="actions">
      {#if saved}<span class="saved" role="status"
          ><Icon name="check" size={15} />{t("Guardado", "Saved")}</span
        >{/if}
      <button
        class="button ghost"
        disabled={!profile || inherited}
        onclick={() => void save({ cacheMode: null, sessionTimeoutMs: null })}
        >{t("Restablecer", "Reset")}</button
      >
    </div>
  </div>
  <div class="row">
    <div>
      <strong>{t("Límite de sesión", "Session limit")}</strong>
      <small id="limit-help"
        >{t(
          `Detiene la sesión al cumplirse el tiempo. De ${MIN_SECONDS} a ${MAX_SECONDS} segundos; vacío usa el valor del motor.`,
          `Stops the session when time runs out. From ${MIN_SECONDS} to ${MAX_SECONDS} seconds; empty uses the engine value.`,
        )}</small
      >
    </div>
    <label class={["seconds input", { invalid: !valid }]}>
      <input
        type="text"
        inputmode="decimal"
        aria-label={t("Límite en segundos", "Limit in seconds")}
        aria-describedby="limit-help"
        aria-invalid={!valid}
        placeholder={t("Automático", "Automatic")}
        disabled={!profile}
        bind:value={seconds}
        oninput={() => (saved = false)}
        onchange={saveSeconds}
      /><span>s</span>
    </label>
  </div>
  <div class="row">
    <div>
      <strong>{t("Caché de conversiones", "Conversion cache")}</strong>
      <small
        >{t(
          "Guarda los recursos ya convertidos para acelerar los siguientes inicios.",
          "Keeps converted resources to speed up later starts.",
        )}</small
      >
    </div>
    <select
      aria-label={t("Caché de conversiones", "Conversion cache")}
      value={profile?.cacheMode ?? ""}
      disabled={!profile}
      onchange={(event) =>
        void save({
          cacheMode: (event.currentTarget.value || null) as CacheMode | null,
        })}
    >
      <option value="">{t("Automático", "Automatic")}</option>
      <option value="readWrite">{cacheLabel("readWrite")}</option>
      <option value="readOnly">{cacheLabel("readOnly")}</option>
      <option value="off">{cacheLabel("off")}</option>
    </select>
  </div>
</section>

<section class="panel">
  <div class="section-header">
    <div>
      <h2>{t("Lo que usará el motor", "What the engine will use")}</h2>
      {#if !effective}<p class="muted">
          {t(
            "Combina este perfil con los ajustes de la instalación. Puede crear su carpeta de datos.",
            "Combines this profile with the installation settings. It may create its data folder.",
          )}
        </p>{/if}
    </div>
    <button
      class="button ghost"
      disabled={!profile ||
        !valid ||
        pending ||
        !app.runner ||
        !!app.active ||
        app.unavailable.has(game.Id)}
      onclick={resolve}
      ><Icon name="refresh" size={16} />{t("Comprobar", "Check")}</button
    >
  </div>
  {#if effective}
    <div class="row">
      <div>
        <strong>{t("Límite de sesión", "Session limit")}</strong>
        <small>{origin(effective.sessionTimeoutMs)}</small>
      </div>
      <span
        >{(effective.sessionTimeoutMs.value / 1000).toLocaleString(
          app.preferences.Language,
        )} s</span
      >
    </div>
    <div class="row">
      <div>
        <strong>{t("Caché de conversiones", "Conversion cache")}</strong>
        <small>{origin(effective.cacheMode)}</small>
      </div>
      <span>{cacheLabel(effective.cacheMode.value)}</span>
    </div>
    {#if effective.ignored.length}
      <p class="muted">
        {t("Claves ignoradas", "Ignored keys")}: {effective.ignored.join(", ")}
      </p>
    {/if}
  {/if}
</section>

<section class="planned">
  <h2>{t("En desarrollo", "In development")}</h2>
  <p class="muted">
    {t(
      "Estos ajustes se activarán aquí cuando el motor los admita.",
      "These settings will be enabled here once the engine supports them.",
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
</section>

<style>
  .panel {
    margin-bottom: 1.1rem;
  }
  .panel .section-header {
    margin-bottom: 0.3rem;
  }
  .section-header p {
    margin-top: 0.4rem;
  }
  .saved {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    color: var(--good);
    font-size: 0.9rem;
  }
  .seconds {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 10rem;
    color: var(--text-2);
  }
  .seconds:focus-within {
    border-color: var(--accent);
  }
  .seconds.invalid {
    border-color: var(--bad);
  }
  .seconds input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
  }
  .planned {
    padding: 1.3rem 0.2rem 0;
  }
  .planned > p {
    margin-top: 0.4rem;
  }
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(18rem, 1fr));
    gap: 1.4rem 2.4rem;
    margin-top: 1.4rem;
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
