<script lang="ts">
  import type { Component } from "svelte";
  import Icon from "../components/Icon.svelte";
  import PadGlyph from "../components/PadGlyph.svelte";
  import { settingsSections } from "../navigation";
  import { app } from "../store.svelte";
  import type { SettingsSection } from "../types";
  import About from "./settings/About.svelte";
  import Appearance from "./settings/Appearance.svelte";
  import Controls from "./settings/Controls.svelte";
  import Engine from "./settings/Engine.svelte";
  import Folders from "./settings/Folders.svelte";
  import General from "./settings/General.svelte";
  import Shortcuts from "./settings/Shortcuts.svelte";
  let { section }: { section: SettingsSection } = $props();
  const t = app.t;
  const pages: Record<SettingsSection, Component> = {
    general: General,
    appearance: Appearance,
    library: Folders,
    controls: Controls,
    engine: Engine,
    shortcuts: Shortcuts,
    about: About,
  };
  let Page = $derived(pages[section]);
  let entry = $derived(
    settingsSections.find((item) => item.id === section) ?? settingsSections[0],
  );
</script>

<div class="settings">
  <nav aria-label={t("Apartados de ajustes", "Settings sections")}>
    <h1>{t("Ajustes", "Settings")}</h1>
    {#each settingsSections as item (item.id)}
      <button
        class={{ current: item.id === section }}
        aria-current={item.id === section ? "true" : undefined}
        data-initial={item.id === section ? "" : undefined}
        onclick={() => app.showSection(item.id)}
        ><Icon
          name={item.icon}
          size={20}
          tone={item.id === section ? "duotone" : "regular"}
        />{t(item.es, item.en)}</button
      >
    {/each}
    {#if app.controller}<p>
        <PadGlyph button="leftTrigger" /><PadGlyph button="rightTrigger" />
      </p>{/if}
  </nav>
  <div class={["content", { wide: section === "controls" }]}>
    <h2>{t(entry.es, entry.en)}</h2>
    <Page />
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
    gap: 0.2rem;
  }
  h1 {
    margin-bottom: 1.1rem;
    padding-left: 0.9rem;
  }
  nav button {
    position: relative;
    isolation: isolate;
    display: flex;
    align-items: center;
    gap: 0.8rem;
    min-height: 2.75rem;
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
  nav button::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    border-radius: 0.6rem;
    transform: skewX(-12deg);
    transition: background 0.14s;
  }
  nav button:hover {
    color: var(--text);
  }
  nav button:hover::before {
    background: var(--hover);
  }
  nav button:focus-visible {
    outline: none;
  }
  nav button:focus-visible::before {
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
  nav p {
    display: flex;
    gap: 0.4rem;
    padding: 0.8rem 1rem;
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
  .content > h2 {
    margin-bottom: 0.3rem;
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
    h1 {
      flex-basis: 100%;
      margin-bottom: 0.4rem;
    }
    nav p {
      display: none;
    }
    .content {
      max-width: none;
    }
  }
</style>
