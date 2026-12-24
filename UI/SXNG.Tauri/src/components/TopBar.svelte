<script lang="ts">
  import { app } from "../store.svelte";
  import { navigation } from "../navigation";
  import { host } from "../window";
  import Icon from "./Icon.svelte";
  import PadGlyph from "./PadGlyph.svelte";
  import Wordmark from "./Wordmark.svelte";
  let { scrolled }: { scrolled: boolean } = $props();
  let maximized = $state(false);
  const t = app.t;
  let current = $derived(
    app.route.page === "game" ? "library" : app.route.page,
  );
  $effect(() => {
    let live = true;
    const refresh = () =>
      void host.maximized().then((value) => {
        if (live) maximized = value;
      });
    refresh();
    const listener = host.onResized(refresh);
    return () => {
      live = false;
      void listener.then((stop) => stop());
    };
  });
</script>

<header class={["bar", { scrolled }]} data-tauri-drag-region>
  <div class="brand" data-tauri-drag-region><Wordmark /></div>
  <nav aria-label={t("Navegación principal", "Main navigation")}>
    {#if app.controller}<PadGlyph button="leftBumper" />{/if}
    {#each navigation as item (item.page)}
      <button
        class={["tab", { current: current === item.page }]}
        aria-current={current === item.page ? "page" : undefined}
        title={t(item.es, item.en)}
        onclick={() => app.open(item.page)}
        ><Icon
          name={item.icon}
          size={20}
          tone={current === item.page ? "duotone" : "regular"}
        /><span>{t(item.es, item.en)}</span></button
      >
    {/each}
    {#if app.controller}<PadGlyph button="rightBumper" />{/if}
  </nav>
  <div class="space" data-tauri-drag-region></div>
  {#if app.ready && !app.runner}
    <button class="engine" onclick={() => app.open("system")}
      ><Icon name="warning" size={17} /><span
        >{t("Motor no disponible", "Engine unavailable")}</span
      ></button
    >
  {/if}
  <button
    class={["search", { compact: app.controller }]}
    aria-label={t("Buscar", "Search")}
    title={t("Buscar (Ctrl+K)", "Search (Ctrl+K)")}
    onclick={() => (app.palette = true)}
  >
    <Icon name="search" size={18} /><span>{t("Buscar", "Search")}</span><kbd
      >Ctrl K</kbd
    >
  </button>
  {#if app.controller}
    <button
      class="icon-button leave"
      aria-label={t("Salir del modo mando", "Leave controller mode")}
      title={t("Salir del modo mando", "Leave controller mode")}
      onclick={() => (app.controller = false)}
      ><Icon name="close" size={18} /></button
    >
  {:else}
    <button
      class="icon-button"
      aria-label={t("Modo mando", "Controller mode")}
      title={t("Modo mando", "Controller mode")}
      onclick={() => (app.controller = true)}
      ><Icon name="gamepad" size={21} /></button
    >
    <div class="window">
      <button
        tabindex="-1"
        aria-label={t("Minimizar", "Minimize")}
        onclick={() => host.minimize()}
        ><Icon name="minimize" size={15} /></button
      >
      <button
        tabindex="-1"
        aria-label={maximized
          ? t("Restaurar", "Restore")
          : t("Maximizar", "Maximize")}
        onclick={() => host.toggleMaximize()}
        ><Icon name={maximized ? "restore" : "maximize"} size={14} /></button
      >
      <button
        class="close"
        tabindex="-1"
        aria-label={t("Cerrar", "Close")}
        onclick={() => host.close()}><Icon name="close" size={15} /></button
      >
    </div>
  {/if}
</header>

<style>
  .bar {
    grid-area: top;
    z-index: 5;
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding-left: calc(max(0px, (100% - 110rem) / 2) + var(--gutter));
    border-bottom: 1px solid transparent;
    background: linear-gradient(#05080bd9 45%, #05080b00) padding-box;
    container-type: inline-size;
    transition: background 0.18s;
  }
  .bar.scrolled {
    background: var(--float);
    backdrop-filter: var(--blur);
    border-color: var(--pane-line);
  }
  .brand {
    display: flex;
    align-items: center;
    align-self: stretch;
    margin-right: 2.7rem;
    flex-shrink: 0;
  }
  .brand :global(.wordmark) {
    pointer-events: none;
  }
  nav {
    display: flex;
    align-items: center;
    gap: 0.35rem;
  }
  .tab {
    position: relative;
    isolation: isolate;
    display: flex;
    align-items: center;
    gap: 0.6rem;
    height: 2.55rem;
    padding: 0 1.05rem;
    border: 0;
    background: transparent;
    color: var(--text-2);
    font-size: 0.97rem;
    font-weight: 500;
    white-space: nowrap;
  }
  .tab::before {
    content: "";
    position: absolute;
    inset: 0;
    z-index: -1;
    border-radius: 0.5rem;
    transform: skewX(-20deg);
    transition: background 0.14s;
  }
  .tab:hover {
    color: var(--text);
  }
  .tab:hover::before {
    background: var(--hover);
  }
  .tab.current {
    color: var(--text);
    font-weight: 600;
  }
  .tab.current::before {
    background: var(--selected);
    box-shadow:
      inset 0 1px 0 var(--line-2),
      inset 0 -2px 0 var(--accent);
  }
  .tab.current :global(svg) {
    color: var(--accent);
  }
  .tab:focus-visible {
    outline: none;
  }
  .tab:focus-visible::before {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  .space {
    flex: 1;
    align-self: stretch;
  }
  .engine {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    height: 2.3rem;
    padding: 0 0.85rem;
    border: 1px solid color-mix(in srgb, var(--bad) 40%, transparent);
    border-radius: 0.65rem;
    background: color-mix(in srgb, var(--bad) 14%, transparent);
    color: var(--bad);
    font-size: 0.9rem;
    font-weight: 600;
    white-space: nowrap;
  }
  .search {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    width: 14rem;
    height: 2.35rem;
    padding: 0 0.45rem 0 0.75rem;
    border: 1px solid var(--pane-line);
    border-radius: 0.7rem;
    background: var(--pane);
    backdrop-filter: var(--blur);
    box-shadow: inset 0 1px 0 var(--ink-3);
    color: var(--text-2);
    text-align: left;
    font-size: 0.92rem;
  }
  .search:hover {
    border-color: var(--line-3);
    color: var(--text);
  }
  .search span {
    flex: 1;
  }
  .search.compact {
    width: 2.35rem;
    padding: 0;
    justify-content: center;
  }
  .search.compact span,
  .search.compact kbd {
    display: none;
  }
  .leave {
    margin-right: var(--gutter);
  }
  .window {
    display: flex;
    align-self: flex-start;
    flex-shrink: 0;
    margin-left: 0.5rem;
  }
  .window button {
    display: grid;
    place-items: center;
    width: 44px;
    height: 36px;
    border: 0;
    background: transparent;
    color: var(--text-2);
  }
  .window button:hover {
    background: var(--hover);
    color: var(--text);
  }
  .window .close:hover {
    background: #d63a32;
    color: #fff;
  }
  @container (max-width: 94rem) {
    .engine + .search kbd {
      display: none;
    }
  }
  @container (max-width: 80rem) {
    .search {
      width: 2.35rem;
      padding: 0;
      justify-content: center;
    }
    .search span,
    .search kbd {
      display: none;
    }
  }
  @container (max-width: 69rem) {
    .tab {
      padding: 0 0.85rem;
    }
    .tab:not(.current) span,
    .engine span {
      display: none;
    }
    .brand {
      margin-right: 1.7rem;
    }
  }
  @container (max-width: 54rem) {
    .tab {
      padding: 0 0.7rem;
    }
    .tab.current span {
      display: none;
    }
  }
  @container (max-width: 48rem) {
    .tab {
      padding: 0 0.45rem;
    }
    .brand {
      margin-right: 1rem;
    }
    .engine {
      padding: 0 0.5rem;
    }
  }
</style>
