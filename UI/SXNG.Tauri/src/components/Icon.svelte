<script lang="ts">
  import { icon, type IconName, type IconTone } from "../icons";
  let {
    name,
    size = 18,
    tone = "regular",
  }: { name: IconName; size?: number; tone?: IconTone } = $props();
</script>

<svg
  style:width={`${size / 15}rem`}
  style:height={`${size / 15}rem`}
  viewBox="0 0 256 256"
  fill="currentColor"
  aria-hidden="true">{@html icon(name, tone)}</svg
>
