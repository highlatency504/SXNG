<script lang="ts">
  import { stickOutput, stickResponse, type Vector } from "../controls";
  import { app } from "../store.svelte";
  import type { StickCurve, StickSettings } from "../types";
  import Setting from "./Setting.svelte";
  import Slider from "./Slider.svelte";
  import Toggle from "./Toggle.svelte";
  let {
    title,
    settings,
    initial,
    input,
    onchange,
  }: {
    title: string;
    settings: StickSettings;
    initial: StickSettings;
    input: Vector;
    onchange: (settings: StickSettings) => void;
  } = $props();
  const RADIUS = 88;
  const STEPS = 40;
  const t = app.t;
  const curves: [StickCurve, string, string][] = [
    ["precise", "Precisa", "Precise"],
    ["linear", "Lineal", "Linear"],
    ["fast", "Rápida", "Fast"],
  ];
  let output = $derived(stickOutput(input, settings));
  let distance = $derived(Math.min(1, Math.hypot(input.x, input.y)));
  let line = $derived(
    Array.from({ length: STEPS + 1 }, (_, index) => {
      const x = index / STEPS;
      return `${(x * 176).toFixed(1)},${(176 - stickResponse(x, settings) * 176).toFixed(1)}`;
    }).join(" "),
  );
  const set = (change: Partial<StickSettings>) =>
    onchange({ ...settings, ...change });
</script>

<section>
  <h3>{title}</h3>
  <div class="layout">
    <div class="plots">
      <svg
        viewBox="-100 -100 200 200"
        role="img"
        aria-label={t("Posición del stick", "Stick position")}
      >
        <circle class="field" r={RADIUS} />
        <path class="axis" d="M-88 0H88M0-88V88" />
        <circle class="outer" r={(RADIUS * settings.outerZone) / 100} />
        <circle class="dead" r={(RADIUS * settings.deadZone) / 100} />
        <circle class="raw" cx={input.x * RADIUS} cy={input.y * RADIUS} r="5" />
        <circle
          class="result"
          cx={output.x * RADIUS}
          cy={output.y * RADIUS}
          r="7"
        />
      </svg>
      <svg
        viewBox="-12 -12 200 200"
        role="img"
        aria-label={t("Curva de respuesta", "Response curve")}
      >
        <rect class="field" width="176" height="176" rx="10" />
        <path class="axis" d="M0 176 176 0" />
        <polyline class="curve" points={line} />
        <circle
          class="result"
          cx={distance * 176}
          cy={176 - stickResponse(distance, settings) * 176}
          r="6"
        />
      </svg>
    </div>
    <div>
      <Slider
        label={t("Zona muerta", "Dead zone")}
        help={t(
          "Ignora el movimiento cercano al centro.",
          "Ignores movement near the center.",
        )}
        value={settings.deadZone}
        initial={initial.deadZone}
        min={0}
        max={50}
        oninput={(deadZone) => set({ deadZone })}
      />
      <Slider
        label={t("Recorrido máximo", "Full travel")}
        help={t(
          "Punto en el que el stick ya cuenta como a fondo.",
          "Point where the stick counts as fully tilted.",
        )}
        value={settings.outerZone}
        initial={initial.outerZone}
        min={60}
        max={100}
        oninput={(outerZone) => set({ outerZone })}
      />
      <Setting label={t("Respuesta", "Response")}>
        <div
          class="segmented"
          role="group"
          aria-label={t("Respuesta", "Response")}
        >
          {#each curves as [curve, es, en] (curve)}
            <button
              aria-pressed={settings.curve === curve}
              onclick={() => set({ curve })}>{t(es, en)}</button
            >
          {/each}
        </div>
      </Setting>
      <Toggle
        label={t("Invertir eje horizontal", "Invert horizontal axis")}
        checked={settings.invertX}
        onchange={(invertX) => set({ invertX })}
      />
      <Toggle
        label={t("Invertir eje vertical", "Invert vertical axis")}
        checked={settings.invertY}
        onchange={(invertY) => set({ invertY })}
      />
    </div>
  </div>
</section>

<style>
  section + :global(section) {
    border-top: 1px solid var(--line);
  }
  section {
    padding: 1.2rem 0;
  }
  h3 {
    margin-bottom: 0.6rem;
    font-family: var(--font-display);
    font-size: 1.08rem;
  }
  .layout {
    display: grid;
    grid-template-columns: 11rem minmax(0, 1fr);
    gap: 1.8rem;
  }
  .plots {
    display: grid;
    gap: 0.6rem;
    align-content: start;
  }
  .field {
    fill: var(--field);
    stroke: var(--line-2);
  }
  .axis {
    fill: none;
    stroke: var(--line);
  }
  .outer {
    fill: none;
    stroke: var(--line-3);
    stroke-dasharray: 3 5;
  }
  .dead {
    fill: #ff8b7c2e;
    stroke: var(--bad);
  }
  .raw {
    fill: none;
    stroke: var(--text-2);
    stroke-width: 2;
  }
  .result {
    fill: var(--accent);
    stroke: #04080a;
    stroke-width: 2;
  }
  .curve {
    fill: none;
    stroke: var(--accent);
    stroke-width: 3;
    stroke-linejoin: round;
  }
  @container (max-width: 34rem) {
    .layout {
      grid-template-columns: minmax(0, 1fr);
    }
    .plots {
      grid-template-columns: repeat(2, minmax(0, 11rem));
    }
  }
</style>
