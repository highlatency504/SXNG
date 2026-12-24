<script lang="ts">
  export type IconName =
    | "home"
    | "library"
    | "layers"
    | "clock"
    | "settings"
    | "heart"
    | "github"
    | "gamepad"
    | "plus"
    | "search"
    | "play"
    | "stop"
    | "star"
    | "folder"
    | "file"
    | "chevron"
    | "check"
    | "external"
    | "close"
    | "warning"
    | "grid";
  let { name, size = 18 }: { name: IconName; size?: number } = $props();
  const paths: Record<IconName, string> = {
    home: "M3 10.2 12 3l9 7.2V21h-6v-6H9v6H3z",
    library: "M4 3h4v18H4z M11 3h4v18h-4z M18 4l4 15-3 1-4-15z",
    layers: "m12 3 10 5-10 5L2 8z M2 12l10 5 10-5 M2 16l10 5 10-5",
    clock: "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z M12 7v5l3 2",
    settings:
      "M12 8.5a3.5 3.5 0 1 0 0 7 3.5 3.5 0 0 0 0-7z M10 3h4l.7 2.4 2 .9 2.2-1.1 2.8 2.8-1.1 2.2.9 2L24 13v2l-2.5.7-.9 2 1.1 2.2-2.8 2.8-2.2-1.1-2 .9L14 24h-4l-.7-1.5-2-.9-2.2 1.1L2 20l1.2-2.2-.9-2L0 15v-2l2.4-.7.9-2L2.2 8l2.8-2.8 2.2 1.1 2-.9z",
    heart: "M12 20 4.7 12.7a5 5 0 0 1 7.3-6.8 5 5 0 0 1 7.3 6.8z",
    github: "m8 6-6 6 6 6 M16 6l6 6-6 6 M14 4l-4 16",
    gamepad:
      "M7 6h10c2 0 3.3 1 4 3l1 5c.6 3-2 4.8-4 3l-2-2H8l-2 2c-2 1.8-4.6 0-4-3l1-5c.7-2 2-3 4-3z M7 9v5 M4.5 11.5h5 M16 10h.1 M19 13h.1",
    plus: "M12 4v16 M4 12h16",
    search: "M10.5 3a7.5 7.5 0 1 0 0 15 7.5 7.5 0 0 0 0-15z M16 16l5 5",
    play: "m8 4 13 8-13 8z",
    stop: "M6 6h12v12H6z",
    star: "m12 3 2.7 5.5 6.1.9-4.4 4.3 1 6.1-5.4-2.9-5.4 2.9 1-6.1-4.4-4.3 6.1-.9z",
    folder: "M3 6h7l2 2h9v12H3z",
    file: "M6 3h8l4 4v14H6z M14 3v5h4",
    chevron: "m9 6 6 6-6 6",
    check: "m4 12 5 5 11-11",
    external: "M14 4h6v6 M20 4l-9 9 M17 13v7H4V7h7",
    close: "m6 6 12 12 M18 6 6 18",
    warning: "M12 3 2 21h20z M12 9v5 M12 17v.1",
    grid: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  };
</script>

<svg
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.65"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"><path d={paths[name]} /></svg
>
