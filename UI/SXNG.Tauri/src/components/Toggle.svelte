<script lang="ts">
  import Setting from "./Setting.svelte";
  import Switch from "./Switch.svelte";
  let {
    label,
    help,
    checked,
    onchange,
  }: {
    label: string;
    help?: string;
    checked: boolean;
    onchange: (value: boolean) => void;
  } = $props();
</script>

<Setting {label} {help}><Switch {label} {checked} {onchange} /></Setting>
