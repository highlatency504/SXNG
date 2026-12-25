import { app } from "./store.svelte";
import type { CacheMode } from "./types";

export function cacheLabel(mode: CacheMode) {
  return {
    readWrite: app.t("Lectura y escritura", "Read and write"),
    readOnly: app.t("Solo lectura", "Read only"),
    off: app.t("Desactivada", "Off"),
  }[mode];
}

export function limitLabel(milliseconds: number | null | undefined) {
  return milliseconds
    ? `${seconds(milliseconds)} s`
    : app.t("Sin límite", "No limit");
}

export function seconds(milliseconds: number) {
  return (milliseconds / 1000).toLocaleString(app.preferences.Language, {
    maximumFractionDigits: 3,
    useGrouping: false,
  });
}
