<script lang="ts">
  import { app } from "../store.svelte";
  import { api } from "../bridge";
  import { navigation, settingsSections } from "../navigation";
  import { matcher } from "../search";
  import { SETTINGS, searchable, settingIds } from "../settings";
  import Artwork from "./Artwork.svelte";
  import Dialog from "./Dialog.svelte";
  import type { IconName } from "../icons";
  import Icon from "./Icon.svelte";
  import type { Game } from "../types";

  interface Command {
    key: string;
    label: string;
    hint?: string;
    icon?: IconName;
    game?: Game;
    run: () => void;
  }
  const MAX_GAMES = 8;
  const MAX_SETTINGS = 8;
  const t = app.t;
  let query = $state("");
  let index = $state(0);
  let list: HTMLDivElement;

  let commands = $derived<Command[]>([
    ...navigation.map((item) => ({
      key: item.page,
      label: t(item.es, item.en),
      icon: item.icon,
      run: () => app.open(item.page),
    })),
    ...settingsSections.map((item) => ({
      key: `settings:${item.id}`,
      label: `${t("Ajustes", "Settings")} · ${t(item.es, item.en)}`,
      icon: item.icon,
      run: () => app.openSettings(item.id),
    })),
    {
      key: "scan",
      label: t("Buscar títulos nuevos", "Find new titles"),
      icon: "refresh",
      run: () => void app.scanFolders(),
    },
    {
      key: "folder",
      label: t("Añadir carpeta", "Add folder"),
      icon: "plus",
      run: () => app.add(true),
    },
    {
      key: "file",
      label: t("Añadir ejecutable", "Add executable"),
      icon: "file",
      run: () => app.add(false),
    },
    {
      key: "controller",
      label: app.controller
        ? t("Salir del modo mando", "Leave controller mode")
        : t("Modo mando", "Controller mode"),
      icon: "gamepad",
      run: () => (app.controller = !app.controller),
    },
    {
      key: "data",
      label: t("Abrir carpeta de datos", "Open data folder"),
      icon: "folder",
      run: () => app.openFolder("data"),
    },
    {
      key: "project",
      label: t("Abrir el proyecto en GitHub", "Open the project on GitHub"),
      icon: "code",
      run: () => void app.task(() => api.project()),
    },
  ]);
  let results = $derived.by<Command[]>(() => {
    const matches = matcher(query);
    const games = app
      .sorted("recent")
      .filter((game) => matches(game.Title))
      .slice(0, matches.empty ? 4 : MAX_GAMES)
      .map((game) => ({
        key: game.Id,
        label: game.Title,
        hint: game.Version ?? undefined,
        game,
        run: () => app.openGame(game.Id),
      }));
    const settings = matches.empty
      ? []
      : settingIds
          .filter((id) => matches(searchable(SETTINGS[id])))
          .slice(0, MAX_SETTINGS)
          .map((id) => {
            const { label, section } = SETTINGS[id];
            const place = settingsSections.find((item) => item.id === section);
            return {
              key: `setting:${id}`,
              label: t(...label),
              hint: place && `${t("Ajustes", "Settings")} · ${t(place.es, place.en)}`,
              icon: place?.icon,
              run: () => app.openSetting(id),
            };
          });
    return [
      ...games,
      ...commands.filter((command) => matches(command.label)),
      ...settings,
    ];
  });
  $effect(() => {
    void query;
    index = 0;
  });
  function choose(command: Command | undefined, play = false) {
    if (!command) return;
    app.palette = false;
    if (play && command.game) app.requestLaunch(command.game);
    else command.run();
  }
  function keydown(event: KeyboardEvent) {
    if (event.key === "Enter") {
      event.preventDefault();
      choose(results[index], event.ctrlKey);
      return;
    }
    const offset =
      event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (!offset || !results.length) return;
    event.preventDefault();
    event.stopPropagation();
    index = (index + offset + results.length) % results.length;
    list.children[index]?.scrollIntoView({ block: "nearest" });
  }
</script>

<Dialog
  label={t("Buscar", "Search")}
  size="wide"
  onclose={() => (app.palette = false)}
>
  <div class="field">
    <Icon name="search" size={20} />
    <input
      data-initial
      type="text"
      role="combobox"
      aria-expanded="true"
      aria-controls="palette-results"
      aria-activedescendant={results[index]
        ? `palette-${results[index].key}`
        : undefined}
      aria-label={t("Buscar títulos y acciones", "Search titles and actions")}
      placeholder={t("Buscar títulos y acciones", "Search titles and actions")}
      autocomplete="off"
      spellcheck="false"
      bind:value={query}
      onkeydown={keydown}
    />
  </div>
  <div
    bind:this={list}
    id="palette-results"
    class="results"
    role="listbox"
    aria-label={t("Resultados", "Results")}
  >
    {#each results as command, position (command.key)}
      <button
        id={`palette-${command.key}`}
        role="option"
        tabindex="-1"
        aria-selected={position === index}
        class={{ selected: position === index }}
        onpointermove={() => (index = position)}
        onclick={(event) => choose(command, event.ctrlKey)}
      >
        {#if command.game}<Artwork
            id={command.game.Id}
            title={command.game.Title}
          />{:else if command.icon}<span class="glyph"
            ><Icon name={command.icon} /></span
          >{/if}
        <span class="label">{command.label}</span>
        {#if command.hint}<small>{command.hint}</small>{/if}
      </button>
    {:else}<p>{t("Sin resultados", "No results")}</p>{/each}
  </div>
  <footer>
    <span><kbd>↵</kbd>{t("Abrir", "Open")}</span>
    <span><kbd>Ctrl</kbd><kbd>↵</kbd>{t("Jugar", "Play")}</span>
    <span><kbd>Esc</kbd>{t("Cerrar", "Close")}</span>
  </footer>
</Dialog>

<style>
  .field {
    display: flex;
    align-items: center;
    gap: 0.9rem;
    padding: 0 1.2rem;
    border-bottom: 1px solid var(--line);
    color: var(--text-2);
  }
  input {
    flex: 1;
    min-width: 0;
    height: 3.6rem;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
    font-size: 1.12rem;
  }
  .results {
    max-height: min(25rem, 52vh);
    padding: 0.5rem;
    overflow-y: auto;
  }
  button {
    display: flex;
    align-items: center;
    gap: 0.9rem;
    width: 100%;
    padding: 0.5rem 0.7rem;
    border: 0;
    border-radius: 0.55rem;
    background: transparent;
    text-align: left;
  }
  button.selected {
    background: var(--ink-4);
  }
  button :global(.artwork) {
    width: 2.3rem;
    flex-shrink: 0;
    border-radius: 0.4rem;
  }
  .glyph {
    display: grid;
    place-items: center;
    width: 2.3rem;
    height: 2.3rem;
    flex-shrink: 0;
    color: var(--text-2);
  }
  .label {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  small {
    color: var(--text-2);
  }
  p {
    padding: 1.6rem;
    text-align: center;
    color: var(--text-2);
  }
  footer {
    display: flex;
    gap: 1.4rem;
    padding: 0.7rem 1.2rem;
    border-top: 1px solid var(--line);
    color: var(--text-2);
    font-size: 0.84rem;
  }
  footer span {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }
</style>
