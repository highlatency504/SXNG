<script lang="ts">
  import { app } from "../store.svelte";
  import { compactDuration, duration, week } from "../format";
  let days = $derived(week(app.sessions));
  let highest = $derived(Math.max(...days.map((day) => day.seconds), 1));
  const t = app.t;
</script>

<ol class="week">
  {#each days as day, index (index)}
    <li class={{ today: day.today, idle: !day.sessions }}>
      <span class="value">{day.seconds ? compactDuration(day.seconds) : ""}</span>
      <span class="track"
        ><i style:height={`${(day.seconds / highest) * 100}%`}></i></span
      >
      <span class="label">{day.label}</span>
      <span class="sr-only"
        >{day.sessions
          ? duration(day.seconds)
          : t("sin sesiones", "no sessions")}</span
      >
    </li>
  {/each}
</ol>

<style>
  .week {
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: 0.6rem;
    margin: 0;
    padding: 0;
    list-style: none;
    height: 11rem;
  }
  li {
    display: grid;
    grid-template-rows: 1.2rem 1fr 1.4rem;
    gap: 0.35rem;
    text-align: center;
    min-width: 0;
  }
  .value {
    font-size: 0.78rem;
    color: var(--text-2);
    white-space: nowrap;
    font-variant-numeric: tabular-nums;
  }
  .track {
    display: flex;
    align-items: flex-end;
    justify-content: center;
    border-bottom: 1px solid var(--line-2);
  }
  i {
    width: min(100%, 2.6rem);
    min-height: 3px;
    border-radius: 0.3rem 0.3rem 0 0;
    background: var(--bar);
    transition: height 0.35s ease-out;
  }
  .today i {
    background: var(--bar-today);
  }
  .idle i {
    min-height: 0;
  }
  .label {
    font-size: 0.84rem;
    color: var(--text-2);
  }
  .today .label {
    color: var(--text);
    font-weight: 600;
  }
</style>
