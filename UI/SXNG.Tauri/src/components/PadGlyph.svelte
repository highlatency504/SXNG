<script lang="ts">
  import { DESCRIPTIONS, buttonName } from "../controls";
  import { pads } from "../pad.svelte";
  import { app } from "../store.svelte";
  import type { KeyTarget, PadButton } from "../types";
  let { button }: { button: KeyTarget } = $props();
  let family = $derived(
    app.preferences.ButtonPrompts === "auto"
      ? (pads.info?.family ?? "xbox")
      : app.preferences.ButtonPrompts,
  );
  let face = $derived(["a", "b", "x", "y"].includes(button));
  let stick = $derived(button.startsWith("move"));
  let direction = $derived(
    { up: 0, right: 90, down: 180, left: 270 }[
      (stick ? button.slice(4).toLowerCase() : button) as "up"
    ],
  );
  let name = $derived(
    stick
      ? app.t(...DESCRIPTIONS[button])
      : buttonName(button as PadButton, family),
  );
  let shape = $derived(
    family === "playstation" && face
      ? {
          a: "M7 7l10 10M17 7 7 17",
          b: "M12 6a6 6 0 1 0 0 12 6 6 0 0 0 0-12Z",
          x: "M7 7h10v10H7Z",
          y: "M12 6.2 18.2 17H5.8Z",
        }[button as "a"]
      : button === "view" && family !== "nintendo"
        ? family === "xbox"
          ? "M5 6h9v9H5ZM10 15v4h9v-9h-5"
          : "M12 6v7M6.5 8.5l2 6M17.5 8.5l-2 6"
        : button === "menu" && family !== "nintendo"
          ? "M6 8h12M6 12h12M6 16h12"
          : undefined,
  );
</script>

<span
  class={["glyph", family, button, { face: face || stick, wide: !face && direction === undefined }]}
  role="img"
  aria-label={name}
>
  {#if stick}
    <svg viewBox="0 0 24 24" aria-hidden="true"
      ><path
        class="line"
        d="M12 18V6.5M7 11.5l5-5 5 5"
        transform={`rotate(${direction} 12 12)`}
      /></svg
    >
  {:else if direction !== undefined}
    <svg viewBox="0 0 24 24" aria-hidden="true"
      ><path
        class="cross"
        d="M9 3h6v6h6v6h-6v6H9v-6H3V9h6Z"
      /><path class="arm" d="M9 3h6v6l-3 2.6L9 9Z" transform={`rotate(${direction} 12 12)`} /></svg
    >
  {:else if shape}
    <svg viewBox="0 0 24 24" aria-hidden="true"
      ><path class="line" d={shape} /></svg
    >
  {:else}<b aria-hidden="true">{name}</b>{/if}
</span>

<style>
  .glyph {
    --tint: var(--text);
    display: inline-grid;
    place-items: center;
    min-width: 1.75rem;
    height: 1.75rem;
    flex-shrink: 0;
    border: 1px solid var(--line-2);
    border-radius: 0.5rem;
    background: var(--glyph, #0c1116);
    box-shadow: inset 0 1px 0 #ffffff1f;
    color: var(--tint);
  }
  .face {
    border-radius: 50%;
  }
  .wide {
    padding-inline: 0.4rem;
  }
  b {
    font-family: var(--font-display);
    font-size: 0.86rem;
    font-weight: 700;
    line-height: 1;
  }
  .xbox.a {
    --tint: #6fdc7f;
  }
  .xbox.b {
    --tint: #ff7a70;
  }
  .xbox.x {
    --tint: #6bb1ff;
  }
  .xbox.y {
    --tint: #ffd166;
  }
  .playstation.a {
    --tint: #8fb4ff;
  }
  .playstation.b {
    --tint: #ff8a8f;
  }
  .playstation.x {
    --tint: #f0a3dc;
  }
  .playstation.y {
    --tint: #72dcc0;
  }
  svg {
    width: 1.2rem;
    height: 1.2rem;
  }
  .line {
    fill: none;
    stroke: currentColor;
    stroke-width: 2.1;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  .cross {
    fill: none;
    stroke: var(--text-3);
    stroke-width: 1.4;
    stroke-linejoin: round;
  }
  .arm {
    fill: var(--accent);
  }
</style>
