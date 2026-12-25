<script lang="ts">
  import { app, type Toast } from "../store.svelte";
  import Icon from "./Icon.svelte";

  function expire(toast: Toast) {
    return (element: HTMLElement) => {
      const lifetime = toast.tone === "error" ? 12000 : toast.action ? 8000 : 5000;
      let timer = 0;
      const start = () => {
        timer = window.setTimeout(() => app.dismiss(toast.id), lifetime);
      };
      const pause = () => clearTimeout(timer);
      start();
      element.addEventListener("pointerenter", pause);
      element.addEventListener("pointerleave", start);
      return () => {
        pause();
        element.removeEventListener("pointerenter", pause);
        element.removeEventListener("pointerleave", start);
      };
    };
  }
</script>

<div class="toasts" aria-live="polite">
  {#each app.toasts as toast (toast.id)}
    <div
      class="toast"
      data-tone={toast.tone}
      role={toast.tone === "error" ? "alert" : "status"}
      {@attach expire(toast)}
    >
      <Icon
        name={toast.tone === "error"
          ? "warning"
          : toast.tone === "success"
            ? "check"
            : "info"}
      />
      <div>
        <strong>{toast.text}</strong>
        {#if toast.detail}<p>{toast.detail}</p>{/if}
      </div>
      {#if toast.action}
        <button
          class="link"
          onclick={() => {
            app.dismiss(toast.id);
            toast.action?.run();
          }}>{toast.action.label}</button
        >
      {/if}
      <button
        class="icon-button"
        aria-label={app.t("Descartar aviso", "Dismiss notice")}
        onclick={() => app.dismiss(toast.id)}><Icon name="close" size={15} /></button
      >
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: 1.4rem;
    bottom: 1.4rem;
    z-index: 50;
    display: grid;
    gap: 0.6rem;
    width: min(25rem, calc(100vw - 2.8rem));
    pointer-events: none;
  }
  .toast {
    display: flex;
    align-items: flex-start;
    gap: 0.75rem;
    padding: 0.8rem 0.6rem 0.8rem 0.95rem;
    border: 1px solid var(--pane-line);
    border-radius: 0.7rem;
    background: var(--float);
    backdrop-filter: var(--blur);
    box-shadow: 0 1rem 2.6rem #0009;
    pointer-events: auto;
    animation: enter 0.2s ease-out;
  }
  .toast > :global(svg) {
    margin-top: 0.15rem;
    color: var(--accent);
  }
  .toast[data-tone="success"] > :global(svg) {
    color: var(--good);
  }
  .toast[data-tone="error"] > :global(svg) {
    color: var(--bad);
  }
  .toast > div {
    flex: 1;
    min-width: 0;
    padding-top: 0.1rem;
    font-size: 0.92rem;
  }
  strong {
    font-weight: 600;
  }
  p {
    margin-top: 0.25rem;
    color: var(--text-2);
    font-size: 0.86rem;
    line-height: 1.45;
    overflow-wrap: anywhere;
    max-height: 7.5em;
    overflow-y: auto;
  }
  .icon-button {
    width: 1.8rem;
    height: 1.8rem;
  }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(0.6rem);
    }
  }
</style>
