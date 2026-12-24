<script lang="ts">
  import type { Snippet } from "svelte";
  let {
    label,
    help,
    children,
  }: { label: string; help?: string; children: Snippet } = $props();
</script>

<div class="row">
  <div>
    <strong>{label}</strong>
    {#if help}<small>{help}</small>{/if}
  </div>
  {@render children()}
</div>
