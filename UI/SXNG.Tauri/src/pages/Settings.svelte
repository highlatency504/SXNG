<script lang="ts">
  import type { Component } from "svelte";
  import Icon from "../components/Icon.svelte";
  import { settingsSections } from "../navigation";
  import { matcher } from "../search";
  import {
    SETTINGS,
    searchable,
    sectionKeys,
    settingIds,
  } from "../settings";
  import { app } from "../store.svelte";
  import type { SettingsSection } from "../types";
  import About from "./settings/About.svelte";
  import Appearance from "./settings/Appearance.svelte";
  import Controls from "./settings/Controls.svelte";
  import Engine from "./settings/Engine.svelte";
  import Folders from "./settings/Folders.svelte";
  import General from "./settings/General.svelte";
  import Shortcuts from "./settings/Shortcuts.svelte";
  import Storage from "./settings/Storage.svelte";
  let { section }: { section: SettingsSection } = $props();
  const t = app.t;
  const pages: Record<SettingsSection, Component> = {
    general: General,
    appearance: Appearance,
    library: Folders,
    storage: Storage,
    controls: Controls,
    engine: Engine,
    shortcuts: Shortcuts,
    about: About,
  };
  let Page = $derived(pages[section]);
  let entry = $derived(
    settingsSections.find((item) => item.id === section) ?? settingsSections[0],
  );
  let query = $state("");
  let field: HTMLInputElement;
  let matches = $derived(matcher(query));
  let results = $derived(
    matches.empty
      ? []
      : settingsSections
          .flatMap((place) =>
            settingIds
              .filter(
                (id) =>
                  SETTINGS[id].section === place.id &&
                  matches(
                    `${searchable(SETTINGS[id])} ${place.es} ${place.en}`,
                  ),
              )
              .map((id) => ({
                id,
                place,
                named: matches(SETTINGS[id].label.join(" ")),
              })),
          )
          .sort((first, second) => Number(second.named) - Number(first.named)),
  );
  let resettable = $derived(
    section === "controls" ? [] : sectionKeys(section),
  );
  $effect.pre(() => {
    void section;
    query = "";
  });
  $effect.pre(() => {
    if (app.spotlight) query = "";
  });
  function search(event: KeyboardEvent) {
    if (event.key === "Escape" && query) {
      event.stopPropagation();
      query = "";
    } else if (event.key === "Enter" && results.length) app.openSetting(results[0].id);
    else if (event.key === "ArrowDown" && results.length) {
      event.preventDefault();
      document.querySelector<HTMLElement>(".results button")?.focus();
    }
  }
</script>

<div class="settings">
  <nav aria-label={t("Apartados de ajustes", "Settings sections")}>
    <div class="head">
      <h1>{t("Ajustes", "Settings")}</h1>
      <label class="search">
        <Icon name="search" size={16} />
        <input
          bind:this={field}
          type="search"
          aria-label={t("Buscar un ajuste", "Search settings")}
          placeholder={t("Buscar un ajuste", "Search settings")}
          spellcheck="false"
          autocomplete="off"
          bind:value={query}
          onkeydown={search}
        />
        {#if query}<button
            class="icon-button"
            aria-label={t("Borrar la búsqueda", "Clear the search")}
            onclick={() => {
              query = "";
              field.focus();
            }}><Icon name="close" size={14} /></button
          >{/if}
      </label>
    </div>
    {#each settingsSections as item (item.id)}
      <button
        class={["place", { current: item.id === section && matches.empty }]}
        aria-current={item.id === section && matches.empty ? "true" : undefined}
        data-initial={item.id === section ? "" : undefined}
        onclick={() => {
          query = "";
          app.showSection(item.id);
        }}
        ><Icon
          name={item.icon}
          size={20}
          tone={item.id === section && matches.empty ? "duotone" : "regular"}
        />{t(item.es, item.en)}</button
      >
    {/each}
  </nav>
  <div
    class={["content", { wide: section === "controls" && matches.empty }]}
  >
    {#if matches.empty}
      <header>
        <h2>{t(entry.es, entry.en)}</h2>
        {#if app.modified(resettable)}<button
            class="link"
            onclick={() =>
              app.restore(
                resettable,
                t(
                  `Apartado ${entry.es} restablecido`,
                  `${entry.en} section reset`,
                ),
              )}
            ><Icon name="undo" size={15} />{t(
              "Restablecer apartado",
              "Reset section",
            )}</button
          >{/if}
      </header>
      <Page />
    {:else}
      <header>
        <h2>{t("Resultados", "Results")}</h2>
        <span class="muted" role="status"
          >{results.length === 1
            ? t("1 ajuste", "1 setting")
            : t(
                `${results.length} ajustes`,
                `${results.length} settings`,
              )}</span
        >
      </header>
      {#if results.length}
        <div class="panel results">
          {#each results as { id, place } (id)}
            {const { label, help } = $derived(SETTINGS[id])}
            <button onclick={() => app.openSetting(id)}>
              <Icon name={place.icon} size={20} />
              <span class="text"
                ><strong>{t(...label)}</strong
                >{#if help}<small>{t(...help)}</small>{/if}</span
              >
              <span class="muted">{t(place.es, place.en)}</span>
              <Icon name="chevron" size={14} />
            </button>
          {/each}
        </div>
      {:else}
        <div class="empty">
          <Icon name="search" size={30} />
          <p>
            {t(
              `Ningún ajuste coincide con «${query.trim()}».`,
              `No setting matches “${query.trim()}”.`,
            )}
          </p>
        </div>
      {/if}
    {/if}
  </div>
</div>

<style>
  .settings {
    display: grid;
    grid-template-columns: 14rem minmax(0, 1fr);
    gap: 3rem;
    align-items: start;
  }
  nav {
    position: sticky;
    top: 6rem;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 0.2rem;
  }
  h1 {
    margin-bottom: 1.1rem;
    padding-left: 0.9rem;
  }
  .place {
    position: relative;
    isolation: isolate;
    display: flex;
    align-items: center;
    gap: 0.8rem;
    min-height: clamp(2.2rem, 5.2dvh, 2.75rem);
    padding: 0 1rem;
    border: 0;
    background: transparent;
    color: var(--text-2);
    font-family: var(--font-display);
    font-size: 1.02rem;
    font-weight: 560;
    text-align: left;
    white-space: nowrap;
  }
  .place::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    border-radius: 0.6rem;
    transform: skewX(-12deg);
    transition: background 0.14s;
  }
  .place:hover {
    color: var(--text);
  }
  .place:hover::before {
    background: var(--hover);
  }
  .place:focus-visible {
    outline: none;
  }
  .place:focus-visible::before {
    outline: 2px solid var(--accent);
    outline-offset: 1px;
  }
  nav .current {
    color: var(--text);
  }
  nav .current::before {
    background: var(--selected);
    box-shadow: inset 3px 0 0 var(--accent);
  }
  nav .current :global(svg) {
    color: var(--accent);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 0.55rem;
    height: 2.5rem;
    margin-bottom: 0.7rem;
    padding: 0 0.3rem 0 0.8rem;
    border: 1px solid var(--line-2);
    border-radius: 0.6rem;
    background: var(--field);
    color: var(--text-3);
  }
  .search:hover {
    border-color: var(--line-3);
  }
  .search:focus-within {
    border-color: var(--accent);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
  }
  .search input::placeholder {
    color: var(--text-3);
  }
  .search input::-webkit-search-cancel-button {
    display: none;
  }
  .search .icon-button {
    width: 1.8rem;
    height: 1.8rem;
  }
  .content > header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
    min-height: 2.2rem;
    margin-bottom: 0.3rem;
  }
  .panel.results {
    padding: 0.5rem;
  }
  .results button {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 1rem;
    width: 100%;
    min-height: 3.4rem;
    padding: 0.6rem 1rem;
    border: 0;
    border-radius: 0.7rem;
    background: transparent;
    text-align: left;
  }
  .results button:hover,
  .results button:focus-visible {
    background: var(--hover);
  }
  .results button > :global(svg) {
    color: var(--text-3);
  }
  .results strong {
    font-weight: 600;
  }
  .results small {
    display: block;
    margin-top: 0.15rem;
    color: var(--text-2);
  }
  .content {
    container: content / inline-size;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1.1rem;
    max-width: 58rem;
  }
  .content.wide {
    max-width: none;
  }
  .content > header h2 {
    font-size: 1.5rem;
    line-height: 2.2rem;
  }
  .content :global(.panel:has(> .row)) {
    padding-block: 0.4rem;
  }
  .content :global(.group) {
    margin-top: 0.7rem;
    font-size: 1.08rem;
  }
  @container page (max-width: 64rem) {
    .settings {
      grid-template-columns: minmax(0, 1fr);
      gap: 1.4rem;
    }
    nav {
      position: static;
      display: flex;
      flex-wrap: wrap;
    }
    .head {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 1.5rem;
      flex-basis: 100%;
      margin-bottom: 0.6rem;
    }
    h1,
    .search {
      margin-bottom: 0;
    }
    .search {
      flex: 0 1 20rem;
    }
    .content {
      max-width: none;
    }
  }
</style>
