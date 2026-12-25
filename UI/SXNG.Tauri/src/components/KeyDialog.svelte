<script lang="ts">
  import { DESCRIPTIONS } from "../controls";
  import { app } from "../store.svelte";
  import type { KeyTarget } from "../types";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  let {
    target,
    onselect,
    onclose,
  }: {
    target: KeyTarget;
    onselect: (code: string | null) => void;
    onclose: () => void;
  } = $props();
  const CAPTURE_SECONDS = 8;
  const t = app.t;
  let area: HTMLDivElement;
  let name = $derived(t(...DESCRIPTIONS[target]));

  $effect(() => {
    const timer = setTimeout(onclose, CAPTURE_SECONDS * 1000);
    window.addEventListener("keydown", keydown, true);
    area.focus();
    return () => {
      clearTimeout(timer);
      window.removeEventListener("keydown", keydown, true);
    };
  });
  function select(code: string | null) {
    onselect(code);
    onclose();
  }
  function keydown(event: KeyboardEvent) {
    event.preventDefault();
    event.stopImmediatePropagation();
    if (event.code && !event.repeat) select(event.code);
  }
</script>

<Dialog label={t(`Asignar ${name}`, `Assign ${name}`)} {onclose}>
  <div class="content">
    <!-- svelte-ignore a11y_no_static_element_interactions, a11y_no_noninteractive_tabindex -->
    <div
      bind:this={area}
      class="area"
      tabindex="0"
      data-initial
      onmouseup={(event) => {
        event.preventDefault();
        event.stopPropagation();
        select(`Mouse${event.button}`);
      }}
      onwheel={(event) => select(event.deltaY < 0 ? "WheelUp" : "WheelDown")}
    >
      <Icon name="keyboard" tone="duotone" size={38} />
      <h2>{name}</h2>
      <p>
        {t(
          "Pulsa una tecla, haz clic aquí con un botón del ratón o gira la rueda.",
          "Press a key, click here with any mouse button or turn the wheel.",
        )}
      </p>
      <span class="time" style:animation-duration={`${CAPTURE_SECONDS}s`}></span>
    </div>
    <div class="actions">
      <button class="button ghost" onclick={() => select(null)}
        >{t("Sin asignar", "Unassigned")}</button
      >
      <button class="button ghost" onclick={onclose}
        >{t("Cancelar", "Cancel")}</button
      >
    </div>
  </div>
</Dialog>

<style>
  .content {
    display: grid;
    gap: 1rem;
    padding: 1.2rem;
  }
  .area {
    position: relative;
    display: grid;
    justify-items: center;
    gap: 0.7rem;
    padding: 2.2rem 1.5rem;
    border: 1px dashed var(--line-3);
    border-radius: 0.8rem;
    background: var(--field);
    text-align: center;
    overflow: hidden;
    outline: none;
  }
  .area > :global(svg) {
    color: var(--accent);
  }
  p {
    max-width: 34ch;
    color: var(--text-2);
  }
  .time {
    position: absolute;
    inset: auto 0 0;
    height: 3px;
    background: var(--accent);
    transform-origin: left;
    animation: time linear forwards;
  }
  .actions {
    justify-content: flex-end;
  }
  @keyframes time {
    to {
      transform: scaleX(0);
    }
  }
</style>
