<script lang="ts">
  import { untrack, type Snippet } from "svelte";
  let {
    label,
    onclose,
    children,
    size = "medium",
  }: {
    label: string;
    onclose: () => void;
    children: Snippet;
    size?: "medium" | "wide";
  } = $props();
  let element: HTMLDialogElement;
  $effect(() => {
    untrack(() => element.showModal());
    element
      .querySelector<HTMLElement>("[data-initial]")
      ?.focus({ preventScroll: true });
  });
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
<dialog
  bind:this={element}
  class={size}
  aria-label={label}
  {onclose}
  onclick={(event) => {
    if (event.target === element) element.close();
  }}
>
  <div class="body">{@render children()}</div>
</dialog>

<style>
  dialog {
    width: min(30rem, calc(100vw - 3rem));
    padding: 0;
    border: 1px solid var(--pane-line);
    border-radius: 0.95rem;
    background: var(--float);
    backdrop-filter: var(--blur);
    color: var(--text);
    box-shadow:
      inset 0 1px 0 var(--line-2),
      0 2rem 6rem #000a;
    overflow: hidden;
    animation: rise 0.18s ease-out;
  }
  dialog.wide {
    width: min(42rem, calc(100vw - 3rem));
    margin-top: 12vh;
  }
  dialog::backdrop {
    background: #0305078c;
    backdrop-filter: blur(0.4rem);
    animation: veil 0.18s ease-out;
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(0.6rem);
    }
  }
  @keyframes veil {
    from {
      opacity: 0;
    }
  }
</style>
