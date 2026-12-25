<script lang="ts">
  import { app } from "./store.svelte";
  import { host } from "./window";
  import { moveFocus, focusFirst, watchGamepads } from "./focus";
  import { navigation } from "./navigation";
  import { ACCENTS, artworkAccent } from "./accent";
  import CommandPalette from "./components/CommandPalette.svelte";
  import ConfirmDialog from "./components/ConfirmDialog.svelte";
  import Icon from "./components/Icon.svelte";
  import LaunchDialog from "./components/LaunchDialog.svelte";
  import Menu from "./components/Menu.svelte";
  import PadHints from "./components/PadHints.svelte";
  import SessionDock from "./components/SessionDock.svelte";
  import StorageDialog from "./components/StorageDialog.svelte";
  import Backdrop from "./components/Backdrop.svelte";
  import Toasts from "./components/Toasts.svelte";
  import TopBar from "./components/TopBar.svelte";
  import Activity from "./pages/Activity.svelte";
  import Game from "./pages/Game.svelte";
  import Home from "./pages/Home.svelte";
  import Library from "./pages/Library.svelte";
  import Settings from "./pages/Settings.svelte";
  import System from "./pages/System.svelte";

  const t = app.t;
  const STAGE_FADE = 460;
  let offset = $state(0);
  let dropping = $state(false);
  let view: HTMLElement | undefined = $state();
  let location = $derived(
    app.route.page === "game" ? `game:${app.route.id}` : app.route.page,
  );

  $effect(() => {
    void app.initialize();
    const stopGamepads = watchGamepads();
    const drop = host.onDrop((state) => {
      dropping = state === "over" && app.ready;
      if (Array.isArray(state) && app.ready) app.drop(state);
    });
    return () => {
      stopGamepads();
      void drop.then((stop) => stop());
    };
  });
  $effect(() => {
    const root = document.documentElement;
    root.lang = app.preferences.Language;
    root.dataset.surface = app.preferences.UseGlass ? "glass" : "graphite";
    root.dataset.motion = app.preferences.Animations ? "on" : "off";
    root.dataset.input = app.controller ? "controller" : "pointer";
    root.style.setProperty("--scale", `${app.preferences.InterfaceScale / 100}`);
    root.style.setProperty(
      "--ambient",
      `${app.preferences.AmbientIntensity / 100}`,
    );
  });
  let muse = $derived((app.stage ?? app.featured)?.Id);
  $effect(() => {
    const choice = app.preferences.Accent;
    const apply = (value: string) =>
      document.documentElement.style.setProperty("--accent", value);
    if (choice !== "artwork" || !muse) {
      apply(ACCENTS[choice === "artwork" ? "aqua" : choice]);
      return;
    }
    let live = true;
    void app
      .artwork(muse, false)
      .then((source) => (source ? artworkAccent(source) : null))
      .catch(() => null)
      .then((color) => {
        if (live) apply(color ?? ACCENTS.aqua);
      });
    return () => {
      live = false;
    };
  });
  let entered = false;
  $effect(() => {
    const enabled = app.controller;
    if (!enabled && !entered) return;
    entered = enabled;
    void host.setFullscreen(enabled);
    if (enabled) requestAnimationFrame(focusFirst);
  });
  let position = $derived(
    app.route.page === "settings" ? `settings:${app.route.section}` : location,
  );
  $effect(() => {
    void position;
    offset = 0;
    if (view) view.scrollTop = 0;
  });
  let running = $derived(!!app.active);
  $effect(() => {
    if (!running) {
      app.now = Date.now();
      const timer = setInterval(() => (app.now = Date.now()), 60_000);
      return () => clearInterval(timer);
    }
    app.now = Date.now();
    const timer = setInterval(() => (app.now = Date.now()), 1000);
    const poll = setInterval(() => void app.refreshSessions(), 5000);
    const closing = host.onCloseRequested(() => {
      app.confirmation = {
        title: t("Hay una sesión en curso", "A session is running"),
        body: t(
          "Al cerrar SXNG se detiene la sesión y se pierde lo que el programa no haya guardado.",
          "Closing SXNG stops the session, and anything the program has not saved is lost.",
        ),
        confirm: t("Detener y cerrar", "Stop and close"),
        danger: true,
        run: () => void host.destroy(),
      };
    });
    return () => {
      clearInterval(timer);
      clearInterval(poll);
      void closing.then((stop) => stop());
    };
  });

  function remeasure(unit: HTMLElement) {
    const observer = new ResizeObserver(() => {
      const shell = unit.parentElement;
      if (!shell) return;
      shell.style.width = "99%";
      void shell.offsetWidth;
      shell.style.width = "";
    });
    observer.observe(unit);
    return () => observer.disconnect();
  }
  function keydown(event: KeyboardEvent) {
    const editing =
      (event.target instanceof HTMLInputElement &&
        (event.target.type !== "range" || /Left|Right/.test(event.key))) ||
      event.target instanceof HTMLSelectElement;
    const modal = !!document.querySelector("dialog[open], [data-menu]");
    if (event.ctrlKey && event.key.toLowerCase() === "k") {
      event.preventDefault();
      if (!modal && app.ready) app.palette = true;
    } else if (event.ctrlKey && event.key.toLowerCase() === "f") {
      event.preventDefault();
      if (!modal)
        document.querySelector<HTMLInputElement>('main input[type="search"]')
          ?.select();
    } else if (event.ctrlKey && event.key === ",") {
      event.preventDefault();
      if (!modal && app.ready) app.open("settings");
    } else if (event.key === "F11") {
      event.preventDefault();
      void host.fullscreen().then((value) => host.setFullscreen(!value));
    } else if (modal) {
      if (!editing && event.key.startsWith("Arrow")) arrow(event);
    } else if (event.altKey && event.key === "ArrowLeft") {
      event.preventDefault();
      app.goBack();
    } else if (event.ctrlKey && /^[1-5]$/.test(event.key)) {
      event.preventDefault();
      app.open(navigation[Number(event.key) - 1].page);
    } else if (event.key === "Escape" && !editing) {
      if (app.controller) app.controller = false;
      else if (app.route.page === "game") app.goBack();
    } else if (!editing && !event.ctrlKey && !event.altKey) arrow(event);
  }
  function arrow(event: KeyboardEvent) {
    const directions = {
      ArrowUp: "up",
      ArrowDown: "down",
      ArrowLeft: "left",
      ArrowRight: "right",
    } as const;
    const direction = directions[event.key as keyof typeof directions];
    if (!direction) return;
    event.preventDefault();
    moveFocus(direction);
  }
</script>

<svelte:window
  onkeydown={keydown}
  onfocus={() => void app.refreshLibrary()}
  onmouseup={(event) => {
    if (event.button === 3 && !document.querySelector("dialog[open]"))
      app.goBack();
  }}
/>
<svelte:document
  oncontextmenu={(event) => {
    if (!(event.target instanceof HTMLInputElement)) event.preventDefault();
  }}
/>

<div class="shell">
  <span class="unit" aria-hidden="true" {@attach remeasure}></span>
  <Backdrop
    game={app.stage ?? app.featured}
    stage={app.stage}
    compact={app.route.page === "game"}
    opacity={Math.max(0, 1 - offset / STAGE_FADE)}
  />
  <TopBar scrolled={offset > 12} />
  <main
    bind:this={view}
    onscroll={(event) => (offset = event.currentTarget.scrollTop)}
  >
    {#if app.failure}
      <section class="empty">
        <Icon name="warning" size={34} />
        <h1>
          {t("No se pudo cargar la biblioteca", "The library could not load")}
        </h1>
        <p class="selectable">{app.failure}</p>
        <button class="button primary" onclick={() => app.initialize()}
          >{t("Reintentar", "Retry")}</button
        >
      </section>
    {:else if app.ready}
      {#key location}
        <div class="page">
          {#if app.route.page === "home"}<Home />
          {:else if app.route.page === "library"}<Library />
          {:else if app.route.page === "activity"}<Activity />
          {:else if app.route.page === "system"}<System />
          {:else if app.route.page === "settings"}<Settings
              section={app.route.section}
            />
          {:else if app.current}<Game
              game={app.current}
              tab={app.route.page === "game" ? app.route.tab : "overview"}
            />
          {:else}
            <section class="empty">
              <Icon name="library" size={34} />
              <h1>
                {t(
                  "Este título ya no está en la biblioteca",
                  "This title is no longer in the library",
                )}
              </h1>
              <button
                class="button primary"
                onclick={() => app.open("library")}
                >{t("Ir a la biblioteca", "Go to the library")}</button
              >
            </section>
          {/if}
        </div>
      {/key}
    {/if}
  </main>
  {#if app.active}<SessionDock session={app.active} />{/if}
  {#if app.controller}<PadHints />{/if}
</div>

{#if dropping}
  <div class="drop">
    <div>
      <Icon name="plus" size={40} />
      <strong
        >{t("Suelta para añadir a la biblioteca", "Drop to add to the library")}</strong
      >
    </div>
  </div>
{/if}
{#if app.palette}<CommandPalette />{/if}
{#if app.space}{#key app.space}<StorageDialog id={app.space} />{/key}{/if}
{#if app.launching}{#key app.launching}<LaunchDialog game={app.launching} />{/key}{/if}
{#if app.confirmation}{#key app.confirmation}<ConfirmDialog
      request={app.confirmation}
    />{/key}{/if}
{#if app.menu}{#key app.menu}<Menu {...app.menu} />{/key}{/if}
<Toasts />

<style>
  .shell {
    display: grid;
    grid-template:
      "top" 4.4rem
      "main" minmax(0, 1fr)
      "dock" auto
      "hints" auto / minmax(0, 1fr);
    height: 100dvh;
    background: var(--ink-1);
  }
  .unit {
    position: absolute;
    width: 1rem;
    visibility: hidden;
  }
  main {
    container: page / inline-size;
    grid-area: top / top / main / main;
    position: relative;
    z-index: 1;
    overflow: hidden auto;
    scroll-padding-block: 5.6rem 1.5rem;
    scrollbar-gutter: stable;
  }
  .page {
    position: relative;
    z-index: 0;
    width: min(100%, 110rem);
    min-height: 100%;
    margin-inline: auto;
    padding: 6rem var(--gutter) 3.5rem;
    animation: page 0.22s ease-out;
  }
  .drop {
    position: fixed;
    inset: 0;
    z-index: 60;
    padding: 1.2rem;
    background: #05080be6;
  }
  .drop div {
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 1rem;
    height: 100%;
    border: 2px dashed var(--accent);
    border-radius: 1rem;
    color: var(--accent);
    font-size: 1.3rem;
  }
  @keyframes page {
    from {
      transform: translateY(0.4rem);
    }
  }
</style>
