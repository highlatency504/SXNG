<script lang="ts">
  import type { Snippet } from "svelte";
  import { anchor } from "../anchor";
  import { SETTINGS, type SettingId } from "../settings";
  import { app } from "../store.svelte";
  import Setting from "./Setting.svelte";
  import Switch from "./Switch.svelte";
  let {
    id,
    help,
    disabled = false,
    children,
  }: {
    id: SettingId;
    help?: string;
    disabled?: boolean;
    children?: Snippet<[string]>;
  } = $props();
  let entry = $derived(SETTINGS[id]);
  let label = $derived(app.t(...entry.label));
  let key = $derived(entry.key);
  let changed = $derived(!!key && !entry.lasting && app.modified([key]));
</script>

<Setting
  {label}
  help={help ?? (entry.help && app.t(...entry.help))}
  reset={key && changed ? () => app.restore([key]) : undefined}
  attach={anchor(id)}
>
  {#if children}{@render children(label)}
  {:else if key}<Switch
      {label}
      {disabled}
      checked={app.preferences[key] === true}
      onchange={(checked) => app.save({ [key]: checked })}
    />{/if}
</Setting>
