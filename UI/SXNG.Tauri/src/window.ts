import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";

const current = getCurrentWindow();

export const host = {
  minimize: () => current.minimize(),
  restore: async () => {
    await current.unminimize();
    await current.setFocus();
  },
  toggleMaximize: () => current.toggleMaximize(),
  close: () => current.close(),
  destroy: () => current.destroy(),
  maximized: () => current.isMaximized(),
  fullscreen: () => current.isFullscreen(),
  setFullscreen: (value: boolean) => current.setFullscreen(value),
  onResized: (handler: () => void) => current.onResized(handler),
  onCloseRequested: (handler: () => void) =>
    current.onCloseRequested((event) => {
      event.preventDefault();
      handler();
    }),
  onDrop: (handler: (state: "over" | "leave" | string[]) => void) =>
    getCurrentWebview().onDragDropEvent(({ payload }) => {
      if (payload.type === "drop") handler(payload.paths);
      else if (payload.type === "leave") handler("leave");
      else handler("over");
    }),
};
