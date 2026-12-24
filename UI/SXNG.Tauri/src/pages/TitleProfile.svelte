<script lang="ts">
  import { untrack } from "svelte";
  import { api } from "../bridge";
  import EngineFields from "../components/EngineFields.svelte";
  import Icon from "../components/Icon.svelte";
  import Setting from "../components/Setting.svelte";
  import Toggle from "../components/Toggle.svelte";
  import { cacheLabel, limitLabel } from "../engine";
  import {
    controlPresets,
    enginePresets,
    type PresetLibrary,
  } from "../presets.svelte";
  import { app } from "../store.svelte";
  import type {
    EffectiveProfile,
    EffectiveValue,
    Game,
    SettingsSection,
    TitleProfile,
  } from "../types";
  let { game }: { game: Game } = $props();
  const t = app.t;
  let profile = $state.raw<TitleProfile | null>(null);
  let effective = $state.raw<EffectiveProfile | null>(null);
  let failure = $state("");
  let saved = $state(false);
  let pending = $state(false);
  let inherited = $derived(
    profile?.cacheMode === null && profile.sessionTimeoutMs === null,
  );
  let base = $derived(
    (enginePresets.assigned(game.Id) ?? enginePresets.fallback)?.settings,
  );

  $effect(() => {
    api
      .profile(game.Id)
      .then((value) => (profile = value), (reason) => (failure = app.describe(reason)));
    untrack(() => {
      void enginePresets.load();
      void controlPresets.load();
    });
  });
  async function save(change: Partial<TitleProfile>) {
    if (!profile) return;
    failure = "";
    const previous = profile;
    try {
      profile = await api.saveProfile(game.Id, { ...profile, ...change });
      effective = null;
      saved = true;
    } catch (reason) {
      profile = { ...previous };
      failure = app.describe(reason);
    }
  }
  async function assign<T>(library: PresetLibrary<T>, id: string) {
    await library.apply({
      type: "assign",
      installation: game.Id,
      id: id || null,
    });
    effective = null;
  }
  function edit<T>(library: PresetLibrary<T>, section: SettingsSection) {
    library.selected = (library.assigned(game.Id) ?? library.fallback)?.id ?? null;
    app.openSettings(section);
  }
  async function resolve() {
    pending = true;
    failure = "";
    try {
      effective = await api.resolveProfile(game.Id);
    } catch (reason) {
      failure = app.describe(reason);
    } finally {
      pending = false;
    }
  }
  function origin(value: EffectiveValue<unknown>) {
    const names: Record<string, string> = {
      default: t("Valor del motor", "Engine default"),
      installation: t("Ajustes de la instalación", "Installation settings"),
      commandLine: t("Perfil de SXNG", "SXNG profile"),
    };
    return [names[value.origin] ?? value.origin, value.fallback]
      .filter(Boolean)
      .join(" · ");
  }
</script>

{#snippet choice<T>(library: PresetLibrary<T>, section: SettingsSection, label: string, help: string)}
  <Setting {label} {help}>
    <div class="choice">
      <select
        aria-label={label}
        disabled={!library.state}
        value={library.state?.assignments[game.Id] ?? ""}
        onchange={(event) => void assign(library, event.currentTarget.value)}
      >
        <option value=""
          >{t("Por defecto", "Default choice")}{library.fallback
            ? ` · ${library.name(library.fallback)}`
            : ""}</option
        >
        {#each library.state?.presets ?? [] as preset (preset.id)}
          <option value={preset.id}>{library.name(preset)}</option>
        {/each}
      </select>
      <button
        class="icon-button"
        disabled={!library.state}
        aria-label={t(`Editar ${label}`, `Edit ${label}`)}
        title={t("Editar el perfil", "Edit the profile")}
        onclick={() => edit(library, section)}
        ><Icon name="pencil" size={17} /></button
      >
    </div>
  </Setting>
{/snippet}

{#if failure}<div class="notice" role="alert">
    <Icon name="warning" /><span class="selectable">{failure}</span>
  </div>{/if}

<section class="panel">
  <div class="section-header">
    <h2>{t("Perfiles", "Profiles")}</h2>
  </div>
  {@render choice(
    controlPresets,
    "controls",
    t("Controles", "Controls"),
    t(
      "Mando, teclado y ratón. Los cambios se aplican la próxima vez que lo inicies.",
      "Controller, keyboard and mouse. Changes apply the next time you start it.",
    ),
  )}
  {@render choice(
    enginePresets,
    "engine",
    t("Motor", "Engine"),
    t(
      "Límite de sesión y caché compartidos entre títulos.",
      "Session limit and cache shared between titles.",
    ),
  )}
</section>

<section class="panel">
  <div class="section-header">
    <div>
      <h2>{t("Solo para este título", "Only for this title")}</h2>
      <p class="muted">
        {t(
          "Tiene prioridad sobre el perfil del motor.",
          "Takes priority over the engine profile.",
        )}
      </p>
    </div>
    <div class="actions">
      {#if saved}<span class="saved" role="status"
          ><Icon name="check" size={15} />{t("Guardado", "Saved")}</span
        >{/if}
      <button
        class="button ghost"
        disabled={!profile || inherited}
        onclick={() => void save({ cacheMode: null, sessionTimeoutMs: null })}
        ><Icon name="undo" size={16} />{t("Restablecer", "Reset")}</button
      >
    </div>
  </div>
  <EngineFields
    value={profile}
    base={base ?? null}
    onchange={(change) => void save(change)}
  />
</section>

<section class="panel">
  <Toggle
    label={t("Preguntar antes de iniciar", "Ask before starting")}
    help={t(
      "Recuerda que el programa se ejecuta con los permisos de tu cuenta.",
      "Reminds you that the program runs with your account permissions.",
    )}
    checked={!game.IsTrusted}
    onchange={(value) => app.setTrusted(game, !value)}
  />
</section>

<section class="panel">
  <div class="section-header">
    <div>
      <h2>{t("Lo que usará el motor", "What the engine will use")}</h2>
      {#if !effective}<p class="muted">
          {t(
            "Combina los perfiles con los ajustes de la instalación. Puede crear su carpeta de datos.",
            "Combines profiles with the installation settings. It may create its data folder.",
          )}
        </p>{/if}
    </div>
    <button
      class="button ghost"
      disabled={!profile ||
        pending ||
        !app.runner ||
        !!app.active ||
        app.unavailable.has(game.Id)}
      onclick={resolve}
      ><Icon name="refresh" size={16} />{t("Comprobar", "Check")}</button
    >
  </div>
  {#if effective}
    <Setting
      label={t("Límite de sesión", "Session limit")}
      help={origin(effective.sessionTimeoutMs)}
      ><span>{limitLabel(effective.sessionTimeoutMs.value)}</span></Setting
    >
    <Setting
      label={t("Caché de conversiones", "Conversion cache")}
      help={origin(effective.cacheMode)}
      ><span>{cacheLabel(effective.cacheMode.value)}</span></Setting
    >
    {#if effective.ignored.length}
      <p class="muted">
        {t("Claves ignoradas", "Ignored keys")}: {effective.ignored.join(", ")}
      </p>
    {/if}
  {/if}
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
  .choice {
    display: flex;
    align-items: center;
    gap: 0.4rem;
  }
  .choice select {
    width: 17rem;
  }
  .saved {
    display: flex;
    align-items: center;
    gap: 0.4rem;
    color: var(--good);
    font-size: 0.9rem;
  }
</style>
