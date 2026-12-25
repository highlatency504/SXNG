<script lang="ts">
  import archivo from "@fontsource-variable/archivo/LICENSE?raw";
  import saira from "@fontsource-variable/saira/LICENSE?raw";
  import phosphor from "../../node_modules/@phosphor-icons/core/LICENSE?raw";
  import tauri from "../../node_modules/@tauri-apps/api/LICENSE-MIT?raw";
  import svelte from "../../node_modules/svelte/LICENSE.md?raw";
  import { app } from "../store.svelte";
  import Dialog from "./Dialog.svelte";
  import Icon from "./Icon.svelte";
  let { onclose }: { onclose: () => void } = $props();
  const entries = [
    { name: "Saira", license: "OFL-1.1", text: saira },
    { name: "Archivo", license: "OFL-1.1", text: archivo },
    { name: "Phosphor Icons", license: "MIT", text: phosphor },
    { name: "Svelte", license: "MIT", text: svelte },
    { name: "Tauri", license: "MIT", text: tauri },
  ];
  let title = $derived(app.t("Licencias de la interfaz", "Interface licenses"));
</script>

<Dialog label={title} size="wide" {onclose}>
  <header>
    <h2>{title}</h2>
    <button
      class="icon-button"
      data-initial
      aria-label={app.t("Cerrar", "Close")}
      onclick={onclose}><Icon name="close" size={16} /></button
    >
  </header>
  <div class="list">
    {#each entries as entry (entry.name)}
      <details name="license">
        <summary
          ><strong>{entry.name}</strong><span>{entry.license}</span><Icon
            name="chevron"
            size={15}
          /></summary
        >
        <pre class="selectable">{entry.text}</pre>
      </details>
    {/each}
  </div>
</Dialog>

<style>
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 1.2rem 1.2rem 0.8rem 1.6rem;
  }
  .list {
    max-height: 60vh;
    padding: 0 1rem 1rem;
    overflow-y: auto;
  }
  details + details {
    border-top: 1px solid var(--line);
  }
  summary {
    display: flex;
    align-items: center;
    gap: 1rem;
    min-height: 3.2rem;
    padding: 0 0.6rem;
    border-radius: 0.55rem;
    cursor: pointer;
    list-style: none;
  }
  summary:hover {
    background: var(--hover);
  }
  summary strong {
    flex: 1;
  }
  summary span {
    color: var(--text-2);
    font-size: 0.9rem;
  }
  summary > :global(svg) {
    transition: transform 0.16s;
  }
  details[open] summary > :global(svg) {
    transform: rotate(90deg);
  }
  pre {
    margin: 0.2rem 0.6rem 1.1rem;
    color: var(--text-2);
    font: 0.82rem/1.55 var(--font-text);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
