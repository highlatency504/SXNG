import { api } from "./bridge";
import { app } from "./store.svelte";
import type { SystemInfo } from "./types";

class Computer {
  info = $state.raw<SystemInfo | null>(null);
  pending = $state(false);
  failure = $state("");
  #loading = false;

  async load() {
    if (this.#loading) return;
    this.#loading = true;
    this.pending = true;
    this.failure = "";
    try {
      this.info = await api.system();
      app.runner = this.info.runner.available;
    } catch (reason) {
      this.failure = app.describe(reason);
    } finally {
      this.#loading = false;
      this.pending = false;
    }
  }
}

export const computer = new Computer();
