<script lang="ts">
  import { buttonName, type PadState } from "../controls";
  import type { PadButton, PadFamily } from "../types";
  let {
    state,
    family,
    highlight,
    label,
  }: {
    state: PadState;
    family: PadFamily;
    highlight: PadButton | null;
    label: string;
  } = $props();
  const TRAVEL = 15;
  const FACE = [
    ["a", 0, 35],
    ["b", 35, 0],
    ["x", -35, 0],
    ["y", 0, -35],
  ] as const;
  const ARMS = [
    ["up", 0],
    ["right", 90],
    ["down", 180],
    ["left", 270],
  ] as const;
  const SIDES = [
    ["leftTrigger", "leftBumper", undefined],
    ["rightTrigger", "rightBumper", "translate(640) scale(-1 1)"],
  ] as const;
  let mirrored = $derived(family === "playstation");
  let cross = $derived(mirrored ? [168, 180] : [246, 258]);
  let sticks = $derived([
    ["leftStick", ...(mirrored ? [252, 262] : [168, 180])],
    ["rightStick", 388, mirrored ? 262 : 258],
  ] as ["leftStick" | "rightStick", number, number][]);
</script>

<svg viewBox="0 0 640 420" role="img" aria-label={label}>
  <defs>
    <linearGradient id="pad-body" x1="0" y1="0" x2="0.25" y2="1">
      <stop offset="0" stop-color="#3a464f" />
      <stop offset="0.45" stop-color="#1d252c" />
      <stop offset="1" stop-color="#11171c" />
    </linearGradient>
    <radialGradient id="pad-cap" cx="0.38" cy="0.3" r="0.85">
      <stop offset="0" stop-color="#46535d" />
      <stop offset="1" stop-color="#151b20" />
    </radialGradient>
    <clipPath id="pad-trigger"
      ><path d="M128 84C124 44 142 20 176 20c26 0 38 18 38 54Z" /></clipPath
    >
  </defs>

  {#each SIDES as [trigger, bumper, transform] (trigger)}
    <g {transform}>
      <g class={["part", { marked: highlight === trigger }]}>
        <path class="key" d="M128 84C124 44 142 20 176 20c26 0 38 18 38 54Z" />
        <rect
          class="amount"
          clip-path="url(#pad-trigger)"
          x="120"
          y={84 - 64 * state.buttons[trigger]}
          width="100"
          height={64 * state.buttons[trigger]}
        />
      </g>
      <g class={["part", { marked: highlight === bumper }]}>
        <path
          class="key"
          style:--on={state.buttons[bumper]}
          d="M104 118C118 92 160 80 236 78v26H130Z"
        />
      </g>
    </g>
  {/each}
  <text class="small" x="172" y="58">{buttonName("leftTrigger", family)}</text>
  <text class="small" x="468" y="58">{buttonName("rightTrigger", family)}</text>

  <path
    class="body"
    d="M194 96c40-10 212-10 252 0 74 4 118 36 138 106 21 76 30 140 8 172-24 33-72 22-103-19-24-32-44-49-80-51H231c-36 2-56 19-80 51-31 41-79 52-103 19-22-32-13-96 8-172 20-70 64-102 138-106Z"
  />
  <path class="edge" d="M196 104c42-9 206-9 248 0 66 4 106 30 126 82" />
  <path class="edge" d="M196 104c-66 4-106 30-126 82" />

  {#each sticks as [name, x, y] (name)}
    {const vector = $derived(state[name])}
    <g class={["part", { marked: highlight === name }]}>
      <circle class="well" cx={x} cy={y} r="43" />
      <g transform={`translate(${vector.x * TRAVEL} ${vector.y * TRAVEL})`}>
        <circle
          class="cap"
          style:--on={state.buttons[name]}
          cx={x}
          cy={y}
          r="29"
        />
        <circle class="grip" cx={x} cy={y} r="21" />
      </g>
    </g>
  {/each}

  <g transform={`translate(${cross[0]} ${cross[1]})`}>
    <circle class="well" r="41" />
    {#each ARMS as [name, angle] (name)}
      <g
        class={["part", { marked: highlight === name }]}
        transform={`rotate(${angle})`}
      >
        <path
          class="key"
          style:--on={state.buttons[name]}
          d="M-10-30c0-3 2-5 5-5H5c3 0 5 2 5 5v18L0-2l-10-10Z"
        />
      </g>
    {/each}
  </g>

  {#each FACE as [name, x, y] (name)}
    <g
      class={["part", { marked: highlight === name }]}
      transform={`translate(${472 + x} ${180 + y})`}
    >
      <circle class="key" style:--on={state.buttons[name]} r="18" />
      <text class={{ lit: state.buttons[name] > 0.5 }}
        >{buttonName(name, family)}</text
      >
    </g>
  {/each}

  {#each [["view", 284], ["menu", 356]] as const as [name, x] (name)}
    <g
      class={["part", { marked: highlight === name }]}
      transform={`translate(${x} 172)`}
    >
      <rect
        class="key"
        style:--on={state.buttons[name]}
        x="-13"
        y="-8"
        width="26"
        height="16"
        rx="8"
      />
    </g>
  {/each}
  <path class="mark" d="m310 128 9-14h11l-9 14Z" />
</svg>

<style>
  svg {
    display: block;
    width: 100%;
    height: auto;
    overflow: visible;
  }
  .body {
    fill: url(#pad-body);
    stroke: #ffffff26;
    stroke-width: 1.5;
  }
  .edge {
    fill: none;
    stroke: #ffffff2e;
    stroke-width: 1.5;
    stroke-linecap: round;
  }
  .key,
  .cap {
    --on: 0;
    fill: color-mix(in srgb, var(--accent) calc(var(--on) * 100%), #262f37);
    stroke: #ffffff2b;
    stroke-width: 1.5;
  }
  .cap {
    fill: color-mix(in srgb, var(--accent) calc(var(--on) * 100%), #323d46);
  }
  .grip {
    fill: url(#pad-cap);
    stroke: #00000073;
  }
  .well {
    fill: #090c0f;
    stroke: #ffffff1f;
    stroke-width: 1.5;
  }
  .amount {
    fill: var(--accent);
  }
  .part {
    transition: filter 0.14s;
  }
  .marked .key,
  .marked .well {
    stroke: var(--accent);
    stroke-width: 3;
  }
  text {
    fill: var(--text);
    font: 700 16px var(--font-display);
    text-anchor: middle;
    dominant-baseline: central;
  }
  text.lit {
    fill: var(--accent-ink);
  }
  text.small {
    font-size: 15px;
    paint-order: stroke;
    stroke: #0008;
    stroke-width: 3px;
  }
  .mark {
    fill: var(--accent);
  }
</style>
