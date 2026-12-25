<script lang="ts">
  import { app } from "../store.svelte";
  import { limitLabel } from "../engine";
  import { exitCode, failure } from "../failure";
  import { day, duration, sessionSeconds, startOfDay, time } from "../format";
  import Artwork from "../components/Artwork.svelte";
  import Icon from "../components/Icon.svelte";
  import Phase from "../components/Phase.svelte";
  import WeekChart from "../components/WeekChart.svelte";
  import type { Phase as SessionPhase, Session } from "../types";

  type Filter = "all" | Extract<SessionPhase, "completed" | "failed" | "cancelled">;
  const t = app.t;
  let filter = $state<Filter>("all");
  let filters = $derived<[Filter, string][]>([
    ["all", t("Todas", "All")],
    ["completed", t("Finalizadas", "Completed")],
    ["failed", t("Con error", "Failed")],
    ["cancelled", t("Canceladas", "Cancelled")],
  ]);
  let totals = $derived(Object.values(app.activity));
  let totalSeconds = $derived(
    totals.reduce((sum, entry) => sum + entry.totalSeconds, 0),
  );
  let totalSessions = $derived(
    totals.reduce((sum, entry) => sum + entry.sessions, 0),
  );
  let favorite = $derived(
    app.sorted("playtime").find((game) => app.activity[game.Id]?.totalSeconds),
  );
  let groups = $derived.by(() => {
    const result: { key: number; label: string; sessions: Session[] }[] = [];
    for (const session of app.finished) {
      if (filter !== "all" && session.phase !== filter) continue;
      const key = startOfDay(Date.parse(session.startedAt));
      const last = result.at(-1);
      if (last?.key === key) last.sessions.push(session);
      else
        result.push({
          key,
          label: day(session.startedAt),
          sessions: [session],
        });
    }
    return result;
  });
  async function copy(session: Session) {
    try {
      await navigator.clipboard.writeText(JSON.stringify(session, null, 2));
      app.toast({
        tone: "success",
        text: t("Diagnóstico copiado", "Diagnostics copied"),
      });
    } catch (reason) {
      app.report(reason);
    }
  }
</script>

<header class="page-header">
  <h1>{t("Actividad", "Activity")}</h1>
  <button
    class="button ghost"
    disabled={!app.finished.length || !!app.active || app.busy}
    onclick={() => app.requestHistoryClear()}
    ><Icon name="trash" size={16} />{t(
      "Borrar historial",
      "Clear history",
    )}</button
  >
</header>
{#if app.storageError}<div class="notice" role="alert">
    <Icon name="warning" /><span class="selectable"
      >{app.describe(app.storageError)}</span
    >
  </div>{/if}

<div class="summary">
  <section class="panel">
    <h2>{t("Últimos 7 días", "Last 7 days")}</h2>
    <WeekChart />
  </section>
  <dl class="panel">
    <div>
      <dt>{t("Tiempo total", "Total time")}</dt>
      <dd>{duration(totalSeconds)}</dd>
    </div>
    <div>
      <dt>{t("Sesiones", "Sessions")}</dt>
      <dd>{totalSessions}</dd>
    </div>
    <div>
      <dt>{t("Título más jugado", "Most played title")}</dt>
      <dd class="name">{favorite?.Title ?? "—"}</dd>
    </div>
  </dl>
</div>

{#if app.finished.length}
  <div class="section-header">
    <h2>{t("Historial", "History")}</h2>
    <div
      class="segmented"
      role="group"
      aria-label={t("Filtrar sesiones", "Filter sessions")}
    >
      {#each filters as [id, label] (id)}<button
          aria-pressed={filter === id}
          onclick={() => (filter = id)}>{label}</button
        >{/each}
    </div>
  </div>
  {#each groups as group (group.key)}
    <h3>{group.label}</h3>
    {#each group.sessions as session (session.id)}
      <details>
        <summary>
          <Artwork id={session.installationId} title={session.title} />
          <strong>{session.title}</strong>
          <span class="muted">{time(session.startedAt)}</span>
          <span class="muted">{duration(sessionSeconds(session))}</span>
          <Phase phase={session.phase} />
          <Icon name="chevron" size={15} />
        </summary>
        <div class="detail">
          {const cause = $derived(failure(session)?.message)}
          {#if app.explain(session)}<p class="selectable failure">
              {app.explain(session)}
            </p>{/if}
          {#if cause && cause !== app.explain(session)}<p class="selectable raw">
              {cause}
            </p>{/if}
          <dl>
            {#if session.guestExitCode !== null}<div>
                <dt>{t("Código de salida", "Exit code")}</dt>
                <dd class="selectable">{exitCode(session.guestExitCode)}</dd>
              </div>{/if}
            {#if session.effectiveProfile}<div>
                <dt>{t("Límite de sesión", "Session limit")}</dt>
                <dd>
                  {limitLabel(session.effectiveProfile.sessionTimeoutMs.value)}
                </dd>
              </div>{/if}
            <div>
              <dt>{t("Identificador", "Identifier")}</dt>
              <dd class="selectable">{session.id}</dd>
            </div>
          </dl>
          <div class="actions">
            <button class="button ghost" onclick={() => void copy(session)}
              ><Icon name="copy" size={16} />{t(
                "Copiar diagnóstico",
                "Copy diagnostics",
              )}</button
            >
            {#if app.games.some((game) => game.Id === session.installationId)}
              <button
                class="button ghost"
                onclick={() => app.openGame(session.installationId)}
                >{t("Ver título", "View title")}</button
              >
              <button
                class="button ghost"
                onclick={() => app.openFolder("logs", session.installationId)}
                ><Icon name="folder" size={16} />{t(
                  "Abrir registros",
                  "Open logs",
                )}</button
              >
            {/if}
          </div>
        </div>
      </details>
    {/each}
  {:else}
    <p class="muted">
      {t("Ninguna sesión con este resultado.", "No session with this result.")}
    </p>
  {/each}
{:else}
  <section class="empty">
    <Icon name="activity" size={34} />
    <h2>{t("Aún no hay sesiones", "No sessions yet")}</h2>
    <p>
      {t(
        "Cuando termine una sesión, aquí quedarán su duración, su resultado y los detalles para diagnosticar errores.",
        "When a session ends, its duration, result and details for diagnosing errors are kept here.",
      )}
    </p>
  </section>
{/if}

<style>
  .summary {
    display: grid;
    grid-template-columns: minmax(0, 1.7fr) minmax(0, 1fr);
    gap: 1.1rem;
    margin-bottom: 2.4rem;
  }
  .summary h2 {
    margin-bottom: 0.9rem;
  }
  .summary dl {
    display: grid;
    align-content: space-around;
    gap: 1rem;
  }
  dt {
    color: var(--text-2);
    font-size: 0.9rem;
  }
  .summary dd {
    margin-top: 0.1rem;
    font-size: 1.75rem;
    font-weight: 650;
    letter-spacing: -0.02em;
  }
  .summary .name {
    font-size: 1.3rem;
    overflow-wrap: anywhere;
  }
  h3 {
    margin: 1.6rem 0 0.4rem;
    color: var(--text-2);
    font-weight: 500;
  }
  h3::first-letter {
    text-transform: uppercase;
  }
  details {
    border-bottom: 1px solid var(--line);
  }
  summary {
    display: grid;
    grid-template-columns: 2.7rem minmax(0, 1fr) 5rem 6rem 7rem 1rem;
    align-items: center;
    gap: 1rem;
    padding: 0.6rem 0.7rem;
    border-radius: 0.55rem;
    list-style: none;
    cursor: pointer;
  }
  summary:hover {
    background: var(--ink-2);
  }
  summary :global(.artwork) {
    border-radius: 0.45rem;
  }
  summary > :global(svg) {
    color: var(--text-3);
    transition: transform 0.16s;
  }
  details[open] summary > :global(svg) {
    transform: rotate(90deg);
  }
  strong {
    font-weight: 600;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .detail {
    padding: 0.4rem 0.7rem 1.3rem 4.4rem;
  }
  .detail dl {
    display: flex;
    flex-wrap: wrap;
    gap: 1rem 2.4rem;
    margin-bottom: 1.1rem;
  }
  .detail dd {
    margin-top: 0.15rem;
    overflow-wrap: anywhere;
  }
  .failure,
  .raw {
    margin-bottom: 1rem;
    line-height: 1.5;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
  .failure {
    color: var(--bad);
  }
  .raw {
    margin-top: -0.6rem;
    font-size: 0.86rem;
    color: var(--text-3);
  }
  @container page (max-width: 68rem) {
    .summary {
      grid-template-columns: minmax(0, 1fr);
    }
    .summary dl {
      grid-template-columns: repeat(3, minmax(0, 1fr));
    }
  }
</style>
