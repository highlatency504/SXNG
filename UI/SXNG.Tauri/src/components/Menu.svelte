<script lang="ts">
  import { app, type MenuItem } from "../store.svelte";
  import Icon from "./Icon.svelte";
  let { x, y, items }: { x: number; y: number; items: MenuItem[] } = $props();
  let element: HTMLDivElement;
  let position = $state({ left: 0, top: 0 });

  $effect(() => {
    const origin = document.activeElement;
    const bounds = element.getBoundingClientRect();
    position = {
      left: Math.max(8, Math.min(x, innerWidth - bounds.width - 8)),
      top: Math.max(8, Math.min(y, innerHeight - bounds.height - 8)),
    };
    element.querySelector<HTMLElement>("button:not(:disabled)")?.focus();
    return () => {
      if (origin instanceof HTMLElement && origin.isConnected) origin.focus();
    };
  });
  function close() {
    app.menu = null;
  }
  function keydown(event: KeyboardEvent) {
    if (event.key === "Escape" || event.key === "Tab") {
      event.preventDefault();
      event.stopPropagation();
      close();
      return;
    }
    const offset =
      event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    if (!offset) return;
    event.preventDefault();
    event.stopPropagation();
    const buttons = Array.from(
      element.querySelectorAll<HTMLElement>("button:not(:disabled)"),
    );
    const index = buttons.indexOf(document.activeElement as HTMLElement);
    buttons[(index + offset + buttons.length) % buttons.length]?.focus();
  }
</script>

<svelte:window
  onpointerdown={(event) => {
    if (!element.contains(event.target as Node)) close();
  }}
  onblur={close}
  onresize={close}
/>
<svelte:document onscrollcapture={close} />

<div
  bind:this={element}
  class="menu"
  role="menu"
  tabindex="-1"
  data-menu
  style:left={`${position.left}px`}
  style:top={`${position.top}px`}
  onkeydown={keydown}
>
  {#each items as item (item.label)}
    <button
      role="menuitem"
      class={{ danger: item.danger }}
      disabled={item.disabled}
      onclick={() => {
        close();
        item.run();
      }}><Icon name={item.icon} size={16} />{item.label}</button
    >
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    z-index: 40;
    min-width: 14.5rem;
    padding: 0.35rem;
    border: 1px solid var(--pane-line);
    border-radius: 0.7rem;
    background: var(--float);
    backdrop-filter: var(--blur);
    box-shadow:
      inset 0 1px 0 var(--line-2),
      0 1.2rem 3.5rem #000a;
    animation: open 0.12s ease-out;
  }
  button {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    width: 100%;
    padding: 0.55rem 0.7rem;
    border: 0;
    border-radius: 0.45rem;
    background: transparent;
    text-align: left;
    font-size: 0.9rem;
  }
  button :global(svg) {
    color: var(--text-2);
  }
  button:not(:disabled):hover,
  button:focus-visible {
    background: var(--ink-4);
    outline: none;
  }
  .danger {
    margin-top: 0.35rem;
    border-top: 1px solid var(--line);
    border-radius: 0 0 0.45rem 0.45rem;
    color: var(--bad);
  }
  .danger :global(svg) {
    color: inherit;
  }
  @keyframes open {
    from {
      opacity: 0;
      transform: translateY(-0.25rem);
    }
  }
</style>
