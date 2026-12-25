<script lang="ts">
  import { app } from "../store.svelte";
  import type { CacheMode, TitleProfile } from "../types";
  import { cacheLabel, seconds as format } from "../engine";
  import Setting from "./Setting.svelte";
  let {
    value,
    base,
    onchange,
  }: {
    value: TitleProfile | null;
    base?: TitleProfile;
    onchange: (change: Partial<TitleProfile>) => void;
  } = $props();
  const MIN_SECONDS = 1;
  const MAX_SECONDS = 600;
  const t = app.t;
  let text = $derived(
    value?.sessionTimeoutMs ? format(value.sessionTimeoutMs) : "",
  );
  let milliseconds = $derived(
    text.trim() === ""
      ? null
      : Math.round(Number(text.replace(",", ".")) * 1000),
  );
  let valid = $derived(
    milliseconds === null ||
      (milliseconds >= MIN_SECONDS * 1000 &&
        milliseconds <= MAX_SECONDS * 1000),
  );
  let inherited = $derived(
    base?.cacheMode
      ? t(
          `Del perfil: ${cacheLabel(base.cacheMode)}`,
          `From profile: ${cacheLabel(base.cacheMode)}`,
        )
      : t("Automático", "Automatic"),
  );
  const id = $props.id();
</script>

<Setting
  label={t("Límite de sesión", "Session limit")}
  help={t(
    `Detiene la sesión al cumplirse el tiempo. De ${MIN_SECONDS} a ${MAX_SECONDS} segundos.`,
    `Stops the session when time runs out. From ${MIN_SECONDS} to ${MAX_SECONDS} seconds.`,
  )}
>
  <label class={["seconds input", { invalid: !valid }]} for={id}>
    <input
      {id}
      type="text"
      inputmode="decimal"
      aria-label={t("Límite en segundos", "Limit in seconds")}
      aria-invalid={!valid}
      placeholder={base?.sessionTimeoutMs
        ? format(base.sessionTimeoutMs)
        : t("Automático", "Automatic")}
      disabled={!value}
      bind:value={text}
      onchange={() => {
        if (valid && milliseconds !== value?.sessionTimeoutMs)
          onchange({ sessionTimeoutMs: milliseconds });
      }}
    /><span>s</span>
  </label>
</Setting>
<Setting
  label={t("Caché de conversiones", "Conversion cache")}
  help={t(
    "Guarda los recursos ya convertidos para acelerar los siguientes inicios.",
    "Keeps converted resources to speed up later starts.",
  )}
>
  <select
    aria-label={t("Caché de conversiones", "Conversion cache")}
    value={value?.cacheMode ?? ""}
    disabled={!value}
    onchange={(event) =>
      onchange({
        cacheMode: (event.currentTarget.value || null) as CacheMode | null,
      })}
  >
    <option value="">{inherited}</option>
    <option value="readWrite">{cacheLabel("readWrite")}</option>
    <option value="readOnly">{cacheLabel("readOnly")}</option>
    <option value="off">{cacheLabel("off")}</option>
  </select>
</Setting>

<style>
  .seconds {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 10rem;
    flex-shrink: 0;
    color: var(--text-2);
  }
  .seconds:focus-within {
    border-color: var(--accent);
  }
  .seconds.invalid {
    border-color: var(--bad);
  }
  .seconds input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: transparent;
    color: var(--text);
  }
</style>
