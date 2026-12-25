import { api } from "./bridge";
import { app } from "./store.svelte";
import type {
  ControlSettings,
  Preset,
  PresetAction,
  PresetKind,
  PresetState,
  TitleProfile,
} from "./types";

export const BASE_PRESET = "00000000-0000-0000-0000-000000000001";
const SAVE_DELAY = 220;

export class PresetLibrary<T> {
  state = $state.raw<PresetState<T> | null>(null);
  selected = $state<string | null>(null);
  current = $derived(this.find(this.selected) ?? this.fallback);

  #queue: Promise<unknown> = Promise.resolve();
  #timer: ReturnType<typeof setTimeout> | undefined;
  #pending: { id: string; settings: T } | null = null;

  constructor(readonly kind: PresetKind) {}

  get fallback() {
    return this.find(this.state?.defaultPreset);
  }
  find(id: string | null | undefined): Preset<T> | undefined {
    return id
      ? this.state?.presets.find((preset) => preset.id === id)
      : undefined;
  }
  assigned(installation: string) {
    return this.find(this.state?.assignments[installation]);
  }
  users(id: string) {
    const assignments = this.state?.assignments ?? {};
    return app.games.filter((game) => assignments[game.Id] === id).length;
  }
  name(preset: Preset<T>) {
    return preset.id === BASE_PRESET
      ? app.t("Predeterminado", "Default")
      : preset.name;
  }

  async load() {
    if (this.state) return;
    await this.#run({ type: "list" });
  }
  async #run(action: PresetAction<T>) {
    const result = this.#queue.then(async () => {
      try {
        this.#accept(await api.presets<T>(this.kind, action));
        return true;
      } catch (reason) {
        app.report(
          reason,
          app.t("No se pudo guardar el perfil", "The profile was not saved"),
        );
        if (action.type !== "list")
          this.state = await api
            .presets<T>(this.kind, { type: "list" })
            .catch(() => this.state);
        return false;
      }
    });
    this.#queue = result;
    return result;
  }
  #accept(state: PresetState<T>) {
    const pending = this.#pending;
    this.state = pending
      ? {
          ...state,
          presets: state.presets.map((preset) =>
            preset.id === pending.id
              ? { ...preset, settings: pending.settings }
              : preset,
          ),
        }
      : state;
  }
  apply(action: PresetAction<T>) {
    this.flush();
    return this.#run(action);
  }

  edit(change: Partial<T>) {
    const preset = this.current;
    if (!preset || !this.state) return;
    if (this.#pending && this.#pending.id !== preset.id) this.flush();
    const settings = { ...preset.settings, ...change };
    this.state = {
      ...this.state,
      presets: this.state.presets.map((item) =>
        item.id === preset.id ? { ...item, settings } : item,
      ),
    };
    this.#pending = { id: preset.id, settings };
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.flush(), SAVE_DELAY);
  }
  flush() {
    clearTimeout(this.#timer);
    const pending = this.#pending;
    this.#pending = null;
    if (pending) void this.#run({ type: "update", ...pending });
  }

  settled() {
    this.flush();
    return this.#queue;
  }

  async create(name: string, settings: T | null) {
    const known = new Set(this.state?.presets.map((preset) => preset.id));
    if (await this.apply({ type: "create", name, settings }))
      this.#selectNew(known);
  }
  async import() {
    await this.settled();
    const known = new Set(this.state?.presets.map((preset) => preset.id));
    const state = await api.importPreset<T>(this.kind);
    if (!state) return;
    this.state = state;
    this.#selectNew(known);
  }
  #selectNew(known: ReadonlySet<string>) {
    this.selected =
      this.state?.presets.find((preset) => !known.has(preset.id))?.id ??
      this.selected;
  }
}

export const controlPresets = new PresetLibrary<ControlSettings>("controls");
export const enginePresets = new PresetLibrary<TitleProfile>("engine");
