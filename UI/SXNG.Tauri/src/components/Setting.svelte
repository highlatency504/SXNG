<script lang="ts">
  import type { Snippet } from "svelte";
  import type { Attachment } from "svelte/attachments";
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";
  let {
    label,
    help,
    reset,
    attach,
    children,
  }: {
    label: string;
    help?: string;
    reset?: () => void;
    attach?: Attachment<HTMLElement>;
    children: Snippet;
  } = $props();
</script>

<div class="row" {@attach attach}>
  <div>
    <strong>{label}</strong>
    {#if help}<small>{help}</small>{/if}
  </div>
  <div class="control">
    {#if reset}<button
        class="icon-button reset"
        aria-label={app.t(`Restablecer ${label}`, `Reset ${label}`)}
        title={app.t("Volver al valor inicial", "Return to the initial value")}
        onclick={reset}><Icon name="undo" size={15} /></button
      >{/if}
    {@render children()}
  </div>
</div>

<style>
  .control {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    min-width: 0;
    max-width: 100%;
  }
  .reset {
    width: 1.9rem;
    height: 1.9rem;
    color: var(--accent);
  }
</style>
