<script lang="ts">
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";
  let {
    label,
    help,
    value,
    initial,
    min,
    max,
    step = 1,
    unit = "%",
    disabled = false,
    oninput,
  }: {
    label: string;
    help?: string;
    value: number;
    initial: number;
    min: number;
    max: number;
    step?: number;
    unit?: string;
    disabled?: boolean;
    oninput: (value: number) => void;
  } = $props();
  const id = $props.id();
</script>

<div class="field">
  <div class="text">
    <label for={id}>{label}</label>
    {#if help}<small id={`${id}-help`}>{help}</small>{/if}
  </div>
  <div class="control">
    {#if value !== initial}<button
        class="icon-button reset"
        aria-label={app.t(`Restablecer ${label}`, `Reset ${label}`)}
        title={app.t(
          `Restablecer (${initial}${unit})`,
          `Reset (${initial}${unit})`,
        )}
        onclick={() => oninput(initial)}><Icon name="undo" size={15} /></button
      >{/if}
    <input
      {id}
      type="range"
      {min}
      {max}
      {step}
      {value}
      {disabled}
      aria-describedby={help ? `${id}-help` : undefined}
      aria-valuetext={`${value}${unit}`}
      style:--fill={`${((value - min) / (max - min)) * 100}%`}
      oninput={(event) => oninput(event.currentTarget.valueAsNumber)}
    />
    <output for={id}>{value}{unit}</output>
  </div>
</div>

<style>
  .field {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 0.6rem 1.5rem;
    flex-wrap: wrap;
    min-height: 3.6rem;
    padding: 0.6rem 0;
  }
  .text {
    flex: 1 1 12rem;
    min-width: 0;
  }
  label {
    font-weight: 600;
  }
  small {
    display: block;
    margin-top: 0.2rem;
    color: var(--text-2);
    line-height: 1.45;
    max-width: 58ch;
  }
  .control {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 0.8rem;
    flex: 1 1 14rem;
    min-width: 0;
  }
  .reset {
    width: 1.9rem;
    height: 1.9rem;
    color: var(--accent);
  }
  input {
    flex: 1;
    min-width: 6rem;
    height: 1.6rem;
    margin: 0;
    background: none;
    appearance: none;
    cursor: pointer;
  }
  input::-webkit-slider-runnable-track {
    height: 0.36rem;
    border-radius: 0.2rem;
    background: linear-gradient(
      90deg,
      var(--accent) var(--fill),
      var(--line-2) var(--fill)
    );
  }
  input::-webkit-slider-thumb {
    width: 0.62rem;
    height: 1.25rem;
    margin-top: -0.445rem;
    border-radius: 0.2rem;
    background: #fff;
    box-shadow: 0 0.15rem 0.5rem #0009;
    transform: skewX(-14deg);
    appearance: none;
  }
  input:focus-visible {
    outline: none;
  }
  input:focus-visible::-webkit-slider-thumb {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  output {
    width: 3.6rem;
    font-family: var(--font-display);
    font-variant-numeric: tabular-nums;
    font-weight: 600;
    text-align: right;
  }
</style>
