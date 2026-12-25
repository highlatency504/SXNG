<script lang="ts">
  import { phaseLabel } from "../format";
  import type { Phase } from "../types";
  let { phase }: { phase: Phase } = $props();
</script>

<span class="phase" data-phase={phase}><i></i>{phaseLabel(phase)}</span>

<style>
  .phase {
    display: inline-flex;
    align-items: center;
    gap: 0.45rem;
    font-size: 0.82rem;
    color: var(--text-2);
    white-space: nowrap;
  }
  i {
    width: 0.5rem;
    height: 0.5rem;
    border-radius: 50%;
    background: currentColor;
  }
  [data-phase="completed"] i {
    color: var(--good);
  }
  [data-phase="running"] {
    color: var(--accent);
  }
  [data-phase="failed"] {
    color: var(--bad);
  }
  [data-phase="cancelling"] {
    color: var(--warn);
  }
</style>
