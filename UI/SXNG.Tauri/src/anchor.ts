import type { Attachment } from "svelte/attachments";
import type { SettingId } from "./settings";
import { app } from "./store.svelte";

const HIGHLIGHT = 1800;

export function anchor(id: SettingId): Attachment<HTMLElement> {
  return (element) => {
    if (app.spotlight !== id) return;
    const frame = requestAnimationFrame(() => {
      const tall = element.offsetHeight > innerHeight / 2;
      element.scrollIntoView({ block: tall ? "start" : "center" });
      const control =
        element.querySelector<HTMLElement>('[aria-selected="true"]') ??
        element.querySelector<HTMLElement>("button:not(.reset), select, input");
      control?.focus({ preventScroll: true });
    });
    element.classList.add("spotlight");
    const timer = setTimeout(() => (app.spotlight = null), HIGHLIGHT);
    return () => {
      cancelAnimationFrame(frame);
      clearTimeout(timer);
      element.classList.remove("spotlight");
    };
  };
}
