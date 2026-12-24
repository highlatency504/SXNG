<script lang="ts" generics="T">
  import { untrack } from "svelte";
  import { api } from "../bridge";
  import { BASE_PRESET, type PresetLibrary } from "../presets.svelte";
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";
  import NameDialog from "./NameDialog.svelte";
  let { library }: { library: PresetLibrary<T> } = $props();
  const t = app.t;
  let naming = $state.raw<{
    title: string;
    value: string;
    confirm: string;
    submit: (name: string) => void;
  } | null>(null);
  let preset = $derived(library.current);
  let isDefault = $derived(preset?.id === library.state?.defaultPreset);
  let users = $derived(preset ? library.users(preset.id) : 0);
  let usage = $derived(
    [
      isDefault &&
        t(
          "Se usa en los títulos sin perfil propio",
          "Used by titles without their own profile",
        ),
      users === 1
        ? t("Asignado a 1 título", "Assigned to 1 title")
        : users > 1 &&
          t(`Asignado a ${users} títulos`, `Assigned to ${users} titles`),
    ]
      .filter(Boolean)
      .join(" · ") ||
      t(
        "Asígnalo desde la configuración de un título",
        "Assign it from a title's configuration",
      ),
  );

  $effect(() => {
    untrack(() => void library.load());
    return () => library.flush();
  });

  function create() {
    naming = {
      title: t("Nuevo perfil", "New profile"),
      value: t("Mi perfil", "My profile"),
      confirm: t("Crear", "Create"),
      submit: (name) => void library.create(name, null),
    };
  }
  function duplicate() {
    if (!preset) return;
    const { settings } = preset;
    naming = {
      title: t("Duplicar perfil", "Duplicate profile"),
      value: t(
        `Copia de ${library.name(preset)}`,
        `Copy of ${library.name(preset)}`,
      ).slice(0, 40),
      confirm: t("Duplicar", "Duplicate"),
      submit: (name) => void library.create(name, settings),
    };
  }
  function more(event: MouseEvent) {
    if (!preset || !library.state) return;
    const { id, name } = preset;
    const { initial } = library.state;
    const base = id === BASE_PRESET;
    const bounds = (event.currentTarget as HTMLElement).getBoundingClientRect();
    app.menu = {
      x: bounds.right - 230,
      y: bounds.bottom + 6,
      items: [
        {
          label: t("Cambiar nombre", "Rename"),
          icon: "pencil",
          disabled: base,
          run: () =>
            (naming = {
              title: t("Cambiar nombre", "Rename"),
              value: name,
              confirm: t("Guardar", "Save"),
              submit: (next) =>
                void library.apply({ type: "rename", id, name: next }),
            }),
        },
        {
          label: t("Restablecer valores", "Reset values"),
          icon: "undo",
          run: () => library.edit({ ...initial }),
        },
        {
          label: t("Importar perfil", "Import profile"),
          icon: "import",
          run: () =>
            void app.task(
              () => library.import(),
              t("No se pudo importar el perfil", "The profile was not imported"),
            ),
        },
        {
          label: t("Exportar perfil", "Export profile"),
          icon: "export",
          run: () =>
            void app.task(
              async () => {
                await library.settled();
                if (await api.exportPreset(library.kind, id))
                  app.toast({
                    tone: "success",
                    text: t("Perfil exportado", "Profile exported"),
                  });
              },
              t("No se pudo exportar el perfil", "The profile was not exported"),
            ),
        },
        {
          label: t("Eliminar perfil", "Delete profile"),
          icon: "trash",
          danger: true,
          disabled: base,
          run: () => remove(id, name),
        },
      ],
    };
  }
  function remove(id: string, name: string) {
    app.confirmation = {
      title: t(`¿Eliminar «${name}»?`, `Delete “${name}”?`),
      body: t(
        "Los títulos que lo usan pasarán al perfil por defecto.",
        "Titles using it will switch to the default profile.",
      ),
      confirm: t("Eliminar", "Delete"),
      danger: true,
      run: () => {
        library.selected = null;
        void library.apply({ type: "remove", id });
      },
    };
  }
</script>

<div class="bar panel">
  <div class="choice">
    <label for={`preset-${library.kind}`}>{t("Perfil", "Profile")}</label>
    <select
      id={`preset-${library.kind}`}
      disabled={!preset}
      value={preset?.id}
      onchange={(event) => {
        library.flush();
        library.selected = event.currentTarget.value;
      }}
    >
      {#each library.state?.presets ?? [] as item (item.id)}
        <option value={item.id}>{library.name(item)}</option>
      {/each}
    </select>
    <small>{usage}</small>
  </div>
  <div class="actions">
    {#if !isDefault && preset}
      <button
        class="button ghost"
        onclick={() =>
          void library.apply({ type: "setDefault", id: preset.id })}
        ><Icon name="pin" size={16} />{t("Usar por defecto", "Use by default")}</button
      >
    {/if}
    <button class="button ghost" disabled={!preset} onclick={duplicate}
      ><Icon name="copy" size={16} />{t("Duplicar", "Duplicate")}</button
    >
    <button class="button ghost" disabled={!preset} onclick={create}
      ><Icon name="plus" size={16} />{t("Nuevo", "New")}</button
    >
    <button
      class="icon-button"
      disabled={!preset}
      aria-label={t("Más opciones del perfil", "More profile options")}
      onclick={more}><Icon name="more" /></button
    >
  </div>
</div>

{#if naming}{#key naming}<NameDialog
      title={naming.title}
      value={naming.value}
      confirm={naming.confirm}
      onsubmit={naming.submit}
      onclose={() => (naming = null)}
    />{/key}{/if}

<style>
  .bar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.9rem 1.5rem;
    flex-wrap: wrap;
    padding: 1rem 1.2rem;
  }
  .choice {
    display: grid;
    grid-template-columns: auto auto;
    align-items: center;
    gap: 0.35rem 0.9rem;
    justify-content: start;
    min-width: 0;
  }
  label {
    font-family: var(--font-display);
    font-weight: 620;
  }
  select {
    min-width: 15rem;
    max-width: 22rem;
    font-weight: 600;
  }
  small {
    grid-column: 2;
    color: var(--text-2);
  }
</style>
