import { api } from "./bridge";
import { app } from "./store.svelte";
import type {
  Backup,
  InstallationUsage,
  StorageArea,
  StorageUsage,
} from "./types";

export type StoragePart = "saves" | "backups" | "cache" | "logs";
export const STORAGE_PARTS: [StoragePart, string, string][] = [
  ["saves", "Partidas", "Saves"],
  ["backups", "Copias", "Copies"],
  ["cache", "Caché", "Cache"],
  ["logs", "Registros", "Logs"],
];
export type Sizes = Record<StoragePart, number>;

export function sizes(usage: InstallationUsage | undefined): Sizes {
  return {
    saves: usage?.saves ?? 0,
    backups: usage?.backups.reduce((sum, copy) => sum + copy.bytes, 0) ?? 0,
    cache: usage?.cache ?? 0,
    logs: usage?.logs ?? 0,
  };
}
export function sum(value: Sizes) {
  return STORAGE_PARTS.reduce((total, [part]) => total + value[part], 0);
}

class Storage {
  usage = $state.raw<StorageUsage | null>(null);
  failure = $state("");
  total = $derived(
    (this.usage?.installations ?? []).map(sizes).reduce(
      (total, value) => ({
        saves: total.saves + value.saves,
        backups: total.backups + value.backups,
        cache: total.cache + value.cache,
        logs: total.logs + value.logs,
      }),
      sizes(undefined),
    ),
  );
  #request = 0;

  find(id: string) {
    return this.usage?.installations.find((usage) => usage.id === id);
  }
  title(id: string) {
    return (
      app.games.find((game) => game.Id === id)?.Title ??
      this.find(id)?.title ??
      app.t("Título desconocido", "Unknown title")
    );
  }
  async load() {
    const request = ++this.#request;
    try {
      const usage = await api.storage();
      if (request !== this.#request) return;
      this.usage = usage;
      this.failure = "";
    } catch (reason) {
      if (request === this.#request) this.failure = app.describe(reason);
    }
  }
  #run(action: () => Promise<StorageUsage>, done: string, failure: string) {
    return app.task(async () => {
      try {
        const usage = await action();
        this.#request += 1;
        this.usage = usage;
      } catch (reason) {
        void this.load();
        throw reason;
      }
      app.toast({ tone: "success", text: done });
    }, failure);
  }

  copy(id: string) {
    void this.#run(
      () => api.backups(id, { type: "create" }),
      app.t("Copia creada", "Copy created"),
      app.t("No se pudo crear la copia", "The copy was not created"),
    );
  }
  requestRestore(id: string, copy: Backup, when: string) {
    app.confirmation = {
      title: app.t("¿Restaurar esta copia?", "Restore this copy?"),
      body: app.t(
        `Las partidas de ${this.title(id)} vuelven a la copia «${when}». Antes se guarda otra con las actuales.`,
        `The saves of ${this.title(id)} go back to the copy “${when}”. The current ones are copied first.`,
      ),
      confirm: app.t("Restaurar", "Restore"),
      run: () =>
        void this.#run(
          () => api.backups(id, { type: "restore", backup: copy.id }),
          app.t("Partidas restauradas", "Saves restored"),
          app.t(
            "No se pudieron restaurar las partidas",
            "The saves were not restored",
          ),
        ),
    };
  }
  requestRemoval(id: string, copy: Backup, when: string) {
    app.confirmation = {
      title: app.t("¿Eliminar esta copia?", "Delete this copy?"),
      body: app.t(
        `La copia «${when}» se borra del disco y no se puede recuperar.`,
        `The copy “${when}” is deleted from the disk and cannot be recovered.`,
      ),
      confirm: app.t("Eliminar", "Delete"),
      danger: true,
      run: () =>
        void this.#run(
          () => api.backups(id, { type: "remove", backup: copy.id }),
          app.t("Copia eliminada", "Copy deleted"),
          app.t("No se pudo eliminar la copia", "The copy was not deleted"),
        ),
    };
  }
  requestClear(area: StorageArea, id?: string) {
    const cache = area === "cache";
    const where = id
      ? app.t(` de ${this.title(id)}`, ` of ${this.title(id)}`)
      : app.t(" de todos los títulos", " of every title");
    app.confirmation = {
      title: cache
        ? app.t("¿Vaciar la caché?", "Clear the cache?")
        : app.t("¿Borrar los registros?", "Clear the logs?"),
      body: cache
        ? app.t(
            `Se borran los recursos convertidos${where}. Se vuelven a crear al jugar, así que el próximo inicio puede tardar más.`,
            `Deletes the converted resources${where}. They are created again while playing, so the next start may take longer.`,
          )
        : app.t(
            `Se borran los registros del motor${where}. Solo sirven para investigar fallos.`,
            `Deletes the engine logs${where}. They are only useful to investigate failures.`,
          ),
      confirm: cache ? app.t("Vaciar", "Clear") : app.t("Borrar", "Clear"),
      danger: true,
      run: () =>
        void this.#run(
          () => api.clearStorage(area, id),
          cache
            ? app.t("Caché vaciada", "Cache cleared")
            : app.t("Registros borrados", "Logs cleared"),
          app.t("No se pudo liberar el espacio", "The space was not freed"),
        ),
    };
  }
}

export const storage = new Storage();
