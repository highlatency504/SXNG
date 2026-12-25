<script lang="ts">
  let {
    label,
    checked,
    disabled = false,
    onchange,
  }: {
    label: string;
    checked: boolean;
    disabled?: boolean;
    onchange: (value: boolean) => void;
  } = $props();
</script>

<button
  class="switch"
  role="switch"
  aria-label={label}
  aria-checked={checked}
  {disabled}
  onclick={() => onchange(!checked)}><span></span></button
>

<style>
  .switch {
    width: 2.9rem;
    height: 1.65rem;
    flex-shrink: 0;
    padding: 0.2rem;
    border: 1px solid var(--line-2);
    border-radius: 1rem;
    background: var(--ink-0);
    transition:
      background 0.16s,
      border-color 0.16s;
  }
  span {
    display: block;
    width: 1.1rem;
    height: 1.1rem;
    border-radius: 50%;
    background: var(--text-2);
    transition: transform 0.16s ease-out;
  }
  .switch[aria-checked="true"] {
    background: var(--accent);
    border-color: transparent;
  }
  .switch[aria-checked="true"] span {
    background: var(--accent-ink);
    transform: translateX(1.2rem);
  }
</style>
