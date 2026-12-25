<script lang="ts">
  import { DESCRIPTIONS, PAD_BUTTONS } from "../controls";
  import { pads } from "../pad.svelte";
  import { app } from "../store.svelte";
  import type { PadButton } from "../types";
  import Dialog from "./Dialog.svelte";
  import PadGlyph from "./PadGlyph.svelte";
  let {
    target,
    source,
    onselect,
    onclose,
  }: {
    target: PadButton;
    source: PadButton | null;
    onselect: (source: PadButton | null) => void;
    onclose: () => void;
  } = $props();
  const t = app.t;
  let name = $derived(t(...DESCRIPTIONS[target]));
  $effect(() => pads.capture(select));
  function select(button: PadButton | null) {
    onselect(button);
    onclose();
  }
</script>

<Dialog label={t(`Asignar ${name}`, `Assign ${name}`)} {onclose}>
  <div class="content">
    <PadGlyph button={target} />
    <div>
      <h2>{name}</h2>
      <p>
        {pads.info
          ? t(
              "Pulsa el botón del mando que quieras usar, o elígelo aquí.",
              "Press the controller button you want to use, or choose it here.",
            )
          : t(
              "Elige qué botón del mando hará esta función.",
              "Choose which controller button performs this function.",
            )}
      </p>
    </div>
    <div class="choices">
      {#each PAD_BUTTONS as button (button)}
        <button
          class={{ current: button === source }}
          data-initial={button === source ? "" : undefined}
          title={t(...DESCRIPTIONS[button])}
          onclick={() => select(button)}><PadGlyph {button} /></button
        >
      {/each}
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
    grid-template-columns: auto 1fr;
    align-items: center;
    gap: 1.2rem 1rem;
    padding: 1.6rem;
  }
  .content > :global(.glyph) {
    zoom: 1.6;
  }
  p {
    margin-top: 0.4rem;
    color: var(--text-2);
  }
  .choices {
    grid-column: 1 / -1;
    display: grid;
    grid-template-columns: repeat(8, 1fr);
    gap: 0.45rem;
  }
  .choices button {
    display: grid;
    place-items: center;
    height: 3rem;
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 0.6rem;
    background: var(--ink-3);
  }
  .choices button:hover {
    border-color: var(--line-3);
    background: var(--ink-4);
  }
  .choices .current {
    border-color: var(--accent);
  }
  .actions {
    grid-column: 1 / -1;
    justify-content: flex-end;
  }
</style>
