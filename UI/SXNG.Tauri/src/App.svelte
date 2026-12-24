<script lang="ts">
  import { onMount } from "svelte";
  import wordmark from "./assets/wordmark.png";
  import appIcon from "../src-tauri/icons/icon.ico";
  import Icon from "./Icon.svelte";
  import type { IconName } from "./Icon.svelte";
  import Artwork from "./Artwork.svelte";
  import TitleProfile from "./TitleProfile.svelte";
  import { api } from "./bridge";
  import type {
    Game,
    Inspection,
    Page,
    Preferences,
    Session,
    Phase,
  } from "./types";

  let preferences = $state<Preferences>({
    Language: "es",
    UseGlass: true,
    Animations: true,
    StartupPage: 0,
    StartMaximized: false,
  });
  let games = $state<Game[]>([]);
  let sessions = $state<Session[]>([]);
  let page = $state<Page>("home");
  let selected = $state<string | null>(null);
  let query = $state("");
  let favoritesOnly = $state(false);
  let controller = $state(false);
  let runner = $state(false);
  let ready = $state(false);
  let busy = $state(false);
  let error = $state("");
  let notice = $state("");
  let historyError = $state<string | null>(null);
  let mounted = false;
  let inspection = $state<Inspection | null>(null);
  let inspectedId = $state<string | null>(null);
  let confirmDialog: HTMLDialogElement;
  let confirmGame = $state<Game | null>(null);
  const t = (es: string, en: string) =>
    preferences.Language === "es" ? es : en;
  const pages: { page: Page; icon: IconName; es: string; en: string }[] = [
    { page: "home", icon: "home", es: "Inicio", en: "Home" },
    { page: "library", icon: "library", es: "Biblioteca", en: "Library" },
    {
      page: "compatibility",
      icon: "layers",
      es: "Compatibilidad",
      en: "Compatibility",
    },
    { page: "sessions", icon: "clock", es: "Sesiones", en: "Sessions" },
    { page: "settings", icon: "settings", es: "Ajustes", en: "Settings" },
  ];
  let active = $derived(
    sessions.find((s) => s.phase === "running" || s.phase === "cancelling"),
  );
  let favorites = $derived(games.filter((game) => game.IsFavorite));
  let chosen = $derived(games.find((game) => game.Id === selected) ?? games[0]);
  let recent = $derived(sessions.filter((s) => s.endedAt).slice(0, 5));
  let weekly = $derived(
    sessions.filter(
      (s) => s.endedAt && Date.parse(s.startedAt) >= Date.now() - 7 * 86400000,
    ),
  );
  let weeklyMinutes = $derived(
    Math.floor(
      weekly.reduce(
        (total, session) =>
          total +
          Math.max(
            0,
            Date.parse(session.endedAt ?? session.startedAt) -
              Date.parse(session.startedAt),
          ),
        0,
      ) / 60000,
    ),
  );
  let featured = $derived(
    games.find((game) => game.Id === sessions[0]?.installationId) ??
      favorites[0] ??
      games[0],
  );
  let visible = $derived(
    games.filter(
      (game) =>
        (!favoritesOnly || game.IsFavorite) &&
        game.Title.toLocaleLowerCase().includes(
          query.trim().toLocaleLowerCase(),
        ),
    ),
  );
  const explain = (reason: unknown) =>
    reason instanceof Error ? reason.message : String(reason);
  let sessionEpoch = 0;
  let refreshSequence = 0;
  function navigate(next: Page) {
    page = next;
    notice = "";
  }
  function select(game: Game) {
    selected = game.Id;
    page = "library";
    favoritesOnly = false;
    query = "";
  }
  async function refreshSessions() {
    const epoch = sessionEpoch;
    const sequence = ++refreshSequence;
    try {
      const result = await api.sessions();
      if (epoch === sessionEpoch && sequence === refreshSequence) {
        sessions = result.sessions;
        historyError = result.storageError;
      }
    } catch (reason) {
      historyError = explain(reason);
    }
  }
  function applySessionUpdate(session: Session) {
    if (!mounted) return;
    const previous = sessions.find((item) => item.id === session.id);
    if (
      previous?.endedAt ||
      (previous?.phase === "cancelling" && session.phase === "running")
    )
      return;
    sessionEpoch += 1;
    sessions = [session, ...sessions.filter((item) => item.id !== session.id)];
    if (session.endedAt) void refreshSessions();
  }
  async function initialize() {
    try {
      const result = await api.bootstrap();
      games = result.games;
      preferences = result.preferences;
      runner = result.runnerAvailable;
      page = preferences.StartupPage === 1 ? "library" : "home";
      await refreshSessions();
      ready = true;
    } catch (reason) {
      error = explain(reason);
    }
  }
  onMount(() => {
    mounted = true;
    void initialize();
    return () => {
      mounted = false;
    };
  });
  $effect(() => {
    if (!active) return;
    const interval = window.setInterval(() => {
      void refreshSessions();
    }, 900);
    return () => {
      clearInterval(interval);
    };
  });
  $effect(() => {
    if (!controller) return;
    let frame = 0;
    let previous: boolean[] = [];
    function poll() {
      const pad = Array.from(navigator.getGamepads?.() ?? []).find(
        (gamepad) => gamepad?.connected,
      );
      if (pad) {
        const pressed = pad.buttons.map((button) => button.pressed);
        for (const [index, direction] of [
          [12, -1],
          [14, -1],
          [13, 1],
          [15, 1],
        ] as const) {
          if (pressed[index] && !previous[index]) moveFocus(direction);
        }
        if (
          pressed[0] &&
          !previous[0] &&
          document.activeElement instanceof HTMLElement
        )
          document.activeElement.click();
        if (pressed[1] && !previous[1]) {
          if (confirmDialog?.open) confirmDialog.close();
          else navigate("home");
        }
        previous = pressed;
      } else previous = [];
      frame = requestAnimationFrame(poll);
    }
    frame = requestAnimationFrame(poll);
    return () => {
      cancelAnimationFrame(frame);
    };
  });
  $effect(() => {
    document.documentElement.lang = preferences.Language;
  });
  function moveFocus(direction: number) {
    const root = confirmDialog?.open ? confirmDialog : document;
    const items = Array.from(
      root.querySelectorAll<HTMLElement>(
        "button:not(:disabled), input:not(:disabled), select:not(:disabled)",
      ),
    ).filter((item) => item.offsetParent !== null);
    if (!items.length) return;
    const index = items.indexOf(document.activeElement as HTMLElement);
    items[
      index < 0 ? 0 : (index + direction + items.length) % items.length
    ]?.focus();
  }
  function handleKeyboard(event: KeyboardEvent) {
    if (
      !controller ||
      event.target instanceof HTMLInputElement ||
      event.target instanceof HTMLSelectElement
    )
      return;
    if (
      ["ArrowDown", "ArrowRight", "ArrowUp", "ArrowLeft"].includes(event.key)
    ) {
      event.preventDefault();
      moveFocus(
        event.key === "ArrowDown" || event.key === "ArrowRight" ? 1 : -1,
      );
    }
  }
  async function task(action: () => Promise<void>) {
    if (busy) return;
    busy = true;
    error = "";
    notice = "";
    try {
      await action();
    } catch (reason) {
      error = explain(reason);
    } finally {
      busy = false;
    }
  }
  function add(directory: boolean) {
    void task(async () => {
      const path = await api.pick(directory);
      if (typeof path !== "string") return;
      const result = await api.import(path);
      games = result.Games;
      if (result.Imported.length) {
        selected = result.Imported[0].Id;
        navigate("library");
      }
      notice = result.Imported.length
        ? t(
            `${result.Added} nuevas instalaciones · ${result.Imported.length} detectadas`,
            `${result.Added} new installations · ${result.Imported.length} detected`,
          )
        : t(
            "No se encontraron ejecutables compatibles para importar.",
            "No supported executable files found for import.",
          );
      if (result.SkippedFolders)
        notice += t(
          ` · ${result.SkippedFolders} carpetas omitidas`,
          ` · ${result.SkippedFolders} folders skipped`,
        );
    });
  }
  function toggleFavorite(game: Game) {
    void task(async () => {
      games = await api.favorite(game.Id, !game.IsFavorite);
    });
  }
  function inspect(game: Game) {
    selected = game.Id;
    navigate("compatibility");
    inspection = null;
    inspectedId = null;
    void task(async () => {
      const result = await api.inspect(game.Id);
      inspection = result;
      inspectedId = game.Id;
    });
  }
  function askToRun(game: Game) {
    confirmGame = game;
    confirmDialog.showModal();
  }
  function runConfirmed() {
    if (!confirmGame) return;
    const game = confirmGame;
    confirmDialog.close();
    void task(async () => {
      applySessionUpdate(await api.start(game.Id, applySessionUpdate));
      await refreshSessions();
      navigate("sessions");
    });
  }
  function cancel(session: Session) {
    void task(async () => {
      await api.cancel(session.id);
      await refreshSessions();
    });
  }
  function save<K extends keyof Preferences>(key: K, value: Preferences[K]) {
    void task(async () => {
      preferences = await api.preferences({ ...preferences, [key]: value });
    });
  }
  function phaseLabel(phase: Phase) {
    return {
      running: t("En ejecución", "Running"),
      cancelling: t("Cancelando", "Cancelling"),
      completed: t("Finalizada", "Completed"),
      failed: t("Error", "Failed"),
      cancelled: t("Cancelada", "Cancelled"),
    }[phase];
  }
  function timestamp(value: string) {
    return new Date(value).toLocaleString(preferences.Language, {
      dateStyle: "medium",
      timeStyle: "short",
    });
  }
  function duration(session: Session) {
    const seconds = Math.max(
      0,
      Math.floor(
        (new Date(session.endedAt ?? Date.now()).getTime() -
          new Date(session.startedAt).getTime()) /
          1000,
      ),
    );
    return seconds >= 60
      ? `${Math.floor(seconds / 60)} min ${seconds % 60} s`
      : `${seconds} s`;
  }
</script>

<svelte:window onkeydown={handleKeyboard} />

<div
  class={[
    "shell",
    {
      graphite: !preferences.UseGlass,
      reduce: !preferences.Animations,
      controller,
    },
  ]}
>
  <aside class="sidebar">
    <div class="brand">
      <img
        class="brand-wordmark"
        src={wordmark}
        alt="SXNG · Next Generation Emulation"
      /><img class="brand-mark" src={appIcon} alt="SXNG" />
    </div>
    <nav aria-label={t("Navegación principal", "Main navigation")}>
      {#each pages as item}
        <button
          class={[
            "nav-item",
            {
              current:
                page === item.page ||
                (page === "titleProfile" && item.page === "library"),
            },
          ]}
          aria-label={t(item.es, item.en)}
          aria-current={page === item.page ||
          (page === "titleProfile" && item.page === "library")
            ? "page"
            : undefined}
          onclick={() => navigate(item.page)}
          ><Icon name={item.icon} size={19} /><span>{t(item.es, item.en)}</span
          ></button
        >
      {/each}
    </nav>
    <div class="sidebar-bottom">
      <button
        class="nav-item secondary-nav"
        disabled
        aria-label={t("Apoyar", "Support")}
        title={t("Próximamente", "Coming soon")}
        ><Icon name="heart" /><span>{t("Apoyar", "Support")}</span></button
      >
      <button
        class="nav-item secondary-nav"
        aria-label="SXNG on Github"
        onclick={() => task(() => api.project())}
        ><Icon name="github" /><span>SXNG on Github</span><Icon
          name="external"
          size={13}
        /></button
      >
      <div class="nav-divider"></div>
      <div class="connection">
        <span class={{ online: runner }}></span>{runner
          ? t("Runner disponible", "Runner available")
          : t("Runner no disponible", "Runner unavailable")}
      </div>
      <button
        class={["controller-button", { enabled: controller }]}
        aria-label={t("Modo mando", "Controller mode")}
        aria-pressed={controller}
        onclick={() => {
          controller = !controller;
          if (controller) moveFocus(1);
        }}
        ><Icon name="gamepad" /><span>{t("Modo mando", "Controller mode")}</span
        ></button
      >
    </div>
  </aside>
  <main>
    <header class="page-header">
      <div>
        <h1>
          {page === "titleProfile"
            ? t("Configuración del título", "Title configuration")
            : t(
                pages.find((item) => item.page === page)?.es ?? "",
                pages.find((item) => item.page === page)?.en ?? "",
              )}
        </h1>
        {#if page === "library"}<p>
            {games.length}
            {games.length === 1
              ? t("instalación local", "local installation")
              : t("instalaciones locales", "local installations")}
          </p>{/if}
        {#if page === "titleProfile" && chosen}<p>{chosen.Title}</p>{/if}
      </div>
      {#if page === "home" || page === "library"}
        <div class="actions">
          <button
            class="button subtle"
            disabled={!ready || busy}
            onclick={() => add(false)}
            ><Icon name="file" />{t("Archivo", "File")}</button
          ><button
            class="button primary"
            disabled={!ready || busy}
            onclick={() => add(true)}
            ><Icon name="plus" />{t("Añadir carpeta", "Add folder")}</button
          >
        </div>
      {/if}
    </header>
    {#if error}<div class="message error" role="alert">
        <Icon name="warning" /><span>{error}</span><button
          aria-label={t("Cerrar aviso", "Dismiss message")}
          onclick={() => (error = "")}><Icon name="close" /></button
        >
      </div>{/if}
    {#if notice}<div class="message" role="status">
        <Icon name="check" /><span>{notice}</span><button
          aria-label={t("Cerrar aviso", "Dismiss message")}
          onclick={() => (notice = "")}><Icon name="close" /></button
        >
      </div>{/if}
    {#if !ready}
      <section class="panel empty">
        <Icon name="library" size={32} />
        <h2>
          {error
            ? t("No se pudo cargar el launcher", "Unable to load launcher")
            : t("Cargando biblioteca…", "Loading library…")}
        </h2>
        {#if error}<button class="button subtle" onclick={initialize}
            >{t("Reintentar", "Retry")}</button
          >{/if}
      </section>
    {:else if page === "home"}
      <div class="dashboard">
        <section class="hero panel">
          {#if featured}
            <Artwork id={featured.Id} title={featured.Title} landscape />
            <div class="hero-body">
              <h2>{featured.Title}</h2>
              <p>
                {t("Instalación local", "Local installation")}{featured.Version
                  ? " · " + featured.Version
                  : ""}
              </p>
              <div class="actions">
                <button
                  class="button primary"
                  disabled={!runner || !!active || busy}
                  onclick={() => askToRun(featured)}
                  ><Icon name="play" />{t("Iniciar", "Launch")}</button
                ><button class="button subtle" onclick={() => select(featured)}
                  >{t("Ver detalles", "View details")}<Icon
                    name="chevron"
                  /></button
                >
              </div>
            </div>
          {:else}
            <div class="hero-body intro">
              <span class="hero-symbol"><Icon name="gamepad" size={35} /></span>
              <h2>
                {t("Tu biblioteca empieza aquí", "Your library starts here")}
              </h2>
              <p>
                {t(
                  "Añade una instalación local para inspeccionarla y gestionar sus sesiones.",
                  "Add a local installation to inspect it and manage its sessions.",
                )}
              </p>
              <button
                class="button primary"
                disabled={busy}
                onclick={() => add(true)}
                ><Icon name="plus" />{t("Añadir carpeta", "Add folder")}</button
              >
            </div>
          {/if}
        </section>
        <section class="panel side-panel">
          <div class="section-title">
            <h2>{t("Favoritos", "Favorites")}</h2>
            <Icon name="star" />
          </div>
          {#each favorites.slice(0, 4) as game (game.Id)}
            <button class="mini-game" onclick={() => select(game)}
              ><Artwork id={game.Id} title={game.Title} /><span
                >{game.Title}</span
              ><Icon name="chevron" size={15} /></button
            >
          {:else}<p class="muted">
              {t(
                "Marca tus instalaciones favoritas desde la biblioteca.",
                "Star installations from your library.",
              )}
            </p>{/each}
          <div class="runtime-status">
            <span class={["status-dot", { online: runner }]}></span>
            <div>
              <strong
                >{runner
                  ? t("Runner disponible", "Runner available")
                  : t("Runner no disponible", "Runner unavailable")}</strong
              ><small
                >{active
                  ? active.title
                  : t("Sin sesión activa", "No active session")}</small
              >
            </div>
          </div>
        </section>
        <section class="panel recent-panel">
          <div class="section-title">
            <h2>{t("Sesiones recientes", "Recent sessions")}</h2>
            <button class="text-button" onclick={() => navigate("sessions")}
              >{t("Ver todas", "View all")}<Icon
                name="chevron"
                size={16}
              /></button
            >
          </div>
          {#each recent as session (session.id)}<div class="session-preview">
              <span class="session-title"
                ><Icon name="clock" />{session.title}</span
              ><span class="muted">{duration(session)}</span><span
                class="phase"
                data-phase={session.phase}>{phaseLabel(session.phase)}</span
              >
            </div>
          {:else}<p class="muted">
              {t(
                "Las sesiones finalizadas aparecerán aquí.",
                "Completed sessions will appear here.",
              )}
            </p>{/each}
        </section>
        <section class="panel activity-panel">
          <div class="section-title">
            <h2>{t("Últimos 7 días", "Last 7 days")}</h2>
            <Icon name="clock" />
          </div>
          <div class="activity-metrics">
            <div>
              <strong>{weekly.length}</strong><small
                >{t("Sesiones", "Sessions")}</small
              >
            </div>
            <div>
              <strong>{weeklyMinutes} <span>min</span></strong><small
                >{t("Tiempo de sesión", "Session time")}</small
              >
            </div>
          </div>
          <button class="text-button" onclick={() => navigate("sessions")}
            >{t("Ver actividad", "View activity")}<Icon
              name="chevron"
              size={16}
            /></button
          >
        </section>
      </div>
    {:else if page === "library"}
      <div class="library-tools">
        <label class="search"
          ><Icon name="search" /><input
            type="search"
            bind:value={query}
            placeholder={t("Buscar en la biblioteca", "Search library")}
            aria-label={t("Buscar en la biblioteca", "Search library")}
          /></label
        ><button
          class={["button subtle", { "chosen-filter": favoritesOnly }]}
          aria-pressed={favoritesOnly}
          onclick={() => (favoritesOnly = !favoritesOnly)}
          ><Icon name="star" />{t("Favoritos", "Favorites")}</button
        >
      </div>
      <div class="library-layout">
        <section
          class="library-grid"
          aria-label={t("Instalaciones", "Installations")}
        >
          {#each visible as game (game.Id)}<button
              class={["game-card", { "selected-card": chosen?.Id === game.Id }]}
              onclick={() => (selected = game.Id)}
              ><Artwork id={game.Id} title={game.Title} />
              <div class="card-copy">
                <strong>{game.Title}</strong><small
                  >{game.Version ??
                    t("Instalación local", "Local installation")}</small
                >
              </div>
              {#if game.IsFavorite}<span class="card-star"
                  ><Icon name="star" size={15} /></span
                >{/if}</button
            >
          {:else}<div class="panel empty">
              <Icon name="grid" size={30} />
              <h2>{t("Sin instalaciones", "No installations")}</h2>
              <p>
                {t(
                  "Añade archivos o cambia el filtro de búsqueda.",
                  "Add files or change the search filter.",
                )}
              </p>
            </div>{/each}
        </section>
        {#if chosen}<section class="panel detail">
            <Artwork id={chosen.Id} title={chosen.Title} landscape />
            <div class="detail-body">
              <div class="section-title">
                <h2>{chosen.Title}</h2>
                <button
                  class={["icon-button", { starred: chosen.IsFavorite }]}
                  disabled={busy}
                  aria-label={t("Cambiar favorito", "Toggle favorite")}
                  aria-pressed={chosen.IsFavorite}
                  onclick={() => toggleFavorite(chosen)}
                  ><Icon name="star" size={21} /></button
                >
              </div>
              <dl>
                <dt>{t("Versión", "Version")}</dt>
                <dd>{chosen.Version ?? "—"}</dd>
                <dt>{t("ID de título", "Title ID")}</dt>
                <dd>{chosen.TitleId ?? "—"}</dd>
                <dt>{t("Ubicación", "Location")}</dt>
                <dd class="path">{chosen.ExecutablePath}</dd>
              </dl>
              <button
                class="button primary wide"
                disabled={!runner || !!active || busy}
                onclick={() => askToRun(chosen)}
                ><Icon name="play" />{t(
                  "Iniciar sesión",
                  "Launch session",
                )}</button
              >
              <button
                class="button subtle wide"
                onclick={() => navigate("titleProfile")}
                ><Icon name="settings" />{t(
                  "Configurar título",
                  "Title configuration",
                )}</button
              >
              <button
                class="button subtle wide"
                disabled={!runner || busy}
                onclick={() => inspect(chosen)}
                ><Icon name="layers" />{t(
                  "Inspeccionar ejecutable",
                  "Inspect executable",
                )}</button
              >
            </div>
          </section>{/if}
      </div>
    {:else if page === "titleProfile" && chosen}
      {#key chosen.Id}
        <TitleProfile
          game={chosen}
          language={preferences.Language}
          runnerAvailable={runner}
          sessionActive={!!active}
          onBack={() => navigate("library")}
        />
      {/key}
    {:else if page === "compatibility"}
      <section class="panel settings-panel">
        <div class="section-title">
          <h2>{t("Inspección de ejecutables", "Executable inspection")}</h2>
        </div>
        <p class="muted">
          {t(
            "Consulta la estructura de un ejecutable local. Los resultados de inspección no certifican compatibilidad con juegos comerciales.",
            "Inspect the structure of a local executable. Inspection results do not certify commercial game compatibility.",
          )}
        </p>
        <div class="inspect-controls">
          <label
            ><span>{t("Instalación", "Installation")}</span><select
              value={chosen?.Id ?? ""}
              onchange={(event) => {
                selected = event.currentTarget.value;
                inspection = null;
                inspectedId = null;
              }}
              disabled={!games.length || busy}
              >{#each games as game}<option value={game.Id}>{game.Title}</option
                >{/each}</select
            ></label
          ><button
            class="button primary"
            disabled={!chosen || !runner || busy}
            onclick={() => chosen && inspect(chosen)}
            ><Icon name="layers" />{t("Inspeccionar", "Inspect")}</button
          >
        </div>
        {#if inspection && inspectedId === chosen?.Id}<div class="metrics">
            <div>
              <small>{t("Arquitectura", "Architecture")}</small><strong
                >{inspection.architecture}</strong
              >
            </div>
            <div>
              <small>{t("Secciones", "Sections")}</small><strong
                >{inspection.sections.length}</strong
              >
            </div>
            <div>
              <small>{t("Punto de entrada", "Entry point")}</small><strong
                >0x{inspection.entryPointRva.toString(16).toUpperCase()}</strong
              >
            </div>
            <div>
              <small>TLS</small><strong
                >{inspection.hasTls ? t("Sí", "Yes") : "No"}</strong
              >
            </div>
          </div>
          <h3>{t("Importaciones", "Imports")}</h3>
          <div class="imports">
            {#each inspection.imports as module}<span>{module}</span
              >{:else}<span class="muted">{t("Ninguna", "None")}</span>{/each}
          </div>{/if}
      </section>
    {:else if page === "sessions"}
      {#if historyError}<div class="message error" role="alert">
          {historyError}
        </div>{/if}
      {#if active}<section class="panel active-session">
          <div>
            <span class="phase" data-phase={active.phase}
              >{phaseLabel(active.phase)}</span
            >
            <h2>{active.title}</h2>
            <p class="muted">{timestamp(active.startedAt)}</p>
          </div>
          <button
            class="button subtle"
            disabled={busy || active.phase === "cancelling"}
            onclick={() => cancel(active)}
            ><Icon name="stop" />{t(
              "Cancelar sesión",
              "Cancel session",
            )}</button
          >
        </section>{/if}
      <section class="panel settings-panel">
        <div class="section-title">
          <h2>{t("Historial de sesiones", "Session history")}</h2>
        </div>
        {#each sessions.filter((session) => session.endedAt) as session (session.id)}<div
            class="history-row"
          >
            <div>
              <strong>{session.title}</strong><small
                >{timestamp(session.startedAt)} · {duration(session)}</small
              >{#if session.detail}<p class="session-error">
                  {session.detail}
                </p>{/if}
            </div>
            <div>
              <span class="phase" data-phase={session.phase}
                >{phaseLabel(session.phase)}</span
              >{#if session.guestExitCode !== null}<small
                  >{t("Código de salida", "Exit code")}: {session.guestExitCode}</small
                >{/if}
            </div>
          </div>
        {:else}<div class="empty">
            <Icon name="clock" size={32} />
            <h2>
              {t(
                "Aún no hay sesiones finalizadas",
                "No completed sessions yet",
              )}
            </h2>
            <p>
              {t(
                "El historial se actualizará al terminar una sesión.",
                "History updates when a session ends.",
              )}
            </p>
          </div>{/each}
      </section>
    {:else if page === "settings"}
      <div class="settings-grid">
        <section class="panel settings-panel">
          <h2>{t("General", "General")}</h2>
          <div class="setting-row">
            <div>
              <strong>{t("Idioma", "Language")}</strong><small
                >{t("Idioma de la interfaz", "Interface language")}</small
              >
            </div>
            <select
              aria-label={t("Idioma", "Language")}
              value={preferences.Language}
              disabled={busy}
              onchange={(event) =>
                save(
                  "Language",
                  event.currentTarget.value === "en" ? "en" : "es",
                )}
              ><option value="es">Español</option><option value="en"
                >English</option
              ></select
            >
          </div>
          <div class="setting-row">
            <div>
              <strong>{t("Pantalla de inicio", "Startup page")}</strong><small
                >{t(
                  "Sección al abrir SXNG",
                  "Section shown when SXNG starts",
                )}</small
              >
            </div>
            <select
              aria-label={t("Pantalla de inicio", "Startup page")}
              value={preferences.StartupPage}
              disabled={busy}
              onchange={(event) =>
                save("StartupPage", event.currentTarget.value === "1" ? 1 : 0)}
              ><option value={0}>{t("Inicio", "Home")}</option><option value={1}
                >{t("Biblioteca", "Library")}</option
              ></select
            >
          </div>
          <div class="setting-row">
            <div>
              <strong>{t("Iniciar maximizado", "Start maximized")}</strong
              ><small
                >{t(
                  "Aplica al próximo inicio",
                  "Applies on next launch",
                )}</small
              >
            </div>
            <button
              class="switch"
              role="switch"
              aria-label={t("Iniciar maximizado", "Start maximized")}
              aria-checked={preferences.StartMaximized}
              disabled={busy}
              onclick={() =>
                save("StartMaximized", !preferences.StartMaximized)}
              ><span></span></button
            >
          </div>
        </section>
        <section class="panel settings-panel">
          <h2>{t("Apariencia", "Appearance")}</h2>
          <div class="setting-row">
            <div>
              <strong>{t("Estilo visual", "Visual style")}</strong><small
                >{t(
                  "Superficies translúcidas o grafito",
                  "Translucent surfaces or graphite",
                )}</small
              >
            </div>
            <select
              aria-label={t("Estilo visual", "Visual style")}
              value={preferences.UseGlass ? "glass" : "graphite"}
              disabled={busy}
              onchange={(event) =>
                save("UseGlass", event.currentTarget.value === "glass")}
              ><option value="glass">Glass</option><option value="graphite"
                >{t("Grafito", "Graphite")}</option
              ></select
            >
          </div>
          <div class="setting-row">
            <div>
              <strong>{t("Animaciones", "Animations")}</strong><small
                >{t(
                  "Transiciones y efectos de interacción",
                  "Transitions and interaction effects",
                )}</small
              >
            </div>
            <button
              class="switch"
              role="switch"
              aria-label={t("Animaciones", "Animations")}
              aria-checked={preferences.Animations}
              disabled={busy}
              onclick={() => save("Animations", !preferences.Animations)}
              ><span></span></button
            >
          </div>
        </section>
      </div>
    {/if}
  </main>
</div>

<dialog bind:this={confirmDialog} class="launch-dialog">
  <div class="section-title">
    <h2>{t("Iniciar sesión experimental", "Start experimental session")}</h2>
    <button
      class="icon-button"
      aria-label={t("Cerrar", "Close")}
      onclick={() => confirmDialog.close()}><Icon name="close" /></button
    >
  </div>
  <p>{confirmGame?.Title}</p>
  <p class="muted">
    {t(
      "El runner actual ejecuta software local de confianza con los permisos de tu cuenta. Usa únicamente ejecutables sintéticos que controles.",
      "The current runner executes trusted local software with your account permissions. Use only synthetic executables that you control.",
    )}
  </p>
  <div class="actions dialog-actions">
    <button class="button subtle" onclick={() => confirmDialog.close()}
      >{t("Cancelar", "Cancel")}</button
    ><button
      class="button primary"
      disabled={busy || !!active}
      onclick={runConfirmed}
      ><Icon name="play" />{t("Confirmar inicio", "Confirm launch")}</button
    >
  </div>
</dialog>
