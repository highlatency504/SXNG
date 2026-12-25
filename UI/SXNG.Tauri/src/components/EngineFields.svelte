<script lang="ts">
  import { anchor } from "../anchor";
  import { app } from "../store.svelte";
  import type { CacheMode, TitleProfile } from "../types";
  import { cacheLabel, limitLabel, seconds } from "../engine";
  import Setting from "./Setting.svelte";
  let {
    value,
    base,
    onchange,
  }: {
    value: TitleProfile | null;
    base?: TitleProfile | null;
    onchange: (change: Partial<TitleProfile>) => void;
  } = $props();
  type Limit = "inherit" | "none" | "seconds";
  const MIN_SECONDS = 1;
  const MAX_SECONDS = 600;
  const INITIAL_SECONDS = 60;
  const t = app.t;
  const id = $props.id();
  let title = $derived(base !== undefined);
  let limit = $derived<Limit>(
    value?.sessionTimeoutMs
      ? "seconds"
      : title && value?.sessionTimeoutMs !== 0
        ? "inherit"
        : "none",
  );
  let text = $derived(
    value?.sessionTimeoutMs ? seconds(value.sessionTimeoutMs) : "",
  );
  let milliseconds = $derived(Math.round(Number(text.replace(",", ".")) * 1000));
  let valid = $derived(
    milliseconds >= MIN_SECONDS * 1000 && milliseconds <= MAX_SECONDS * 1000,
  );
  function setLimit(choice: Limit) {
    onchange({
      sessionTimeoutMs:
        choice === "seconds"
          ? INITIAL_SECONDS * 1000
          : choice === "none" && title
            ? 0
            : null,
    });
  }
  let inherited = $derived(
    base?.cacheMode
      ? t(
          `Del perfil: ${cacheLabel(base.cacheMode)}`,
          `From profile: ${cacheLabel(base.cacheMode)}`,
        )
      : t("Automático", "Automatic"),
  );
</script>

<Setting
  attach={anchor("sessionLimit")}
  label={t("Límite de sesión", "Session limit")}
  help={limit === "seconds"
    ? t(
        `El juego se cierra al cumplirse el tiempo. De ${MIN_SECONDS} a ${MAX_SECONDS} segundos.`,
        `The game closes when time runs out. From ${MIN_SECONDS} to ${MAX_SECONDS} seconds.`,
      )
    : t(
        "Cierra el juego pasado un tiempo. Útil para hacer pruebas.",
        "Closes the game after some time. Useful for testing.",
      )}
>
  <div class="limit">
    {#if limit === "seconds"}
      <label class={["seconds input", { invalid: !valid }]} for={id}>
        <input
          {id}
          type="text"
          inputmode="decimal"
          aria-label={t("Límite en segundos", "Limit in seconds")}
          aria-invalid={!valid}
          bind:value={text}
          onchange={() => {
            if (valid && milliseconds !== value?.sessionTimeoutMs)
              onchange({ sessionTimeoutMs: milliseconds });
          }}
        /><span>s</span>
      </label>
    {/if}
    <select
      aria-label={t("Límite de sesión", "Session limit")}
      value={limit}
      disabled={!value}
      onchange={(event) => setLimit(event.currentTarget.value as Limit)}
    >
      {#if title}<option value="inherit"
          >{t("Del perfil", "From profile")}: {limitLabel(
            base?.sessionTimeoutMs,
          )}</option
        >{/if}
      <option value="none">{t("Sin límite", "No limit")}</option>
      <option value="seconds">{t("Limitar", "Limit")}</option>
    </select>
  </div>
</Setting>
<Setting
  attach={anchor("conversionCache")}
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
  select {
    min-width: 13.5rem;
  }
  .limit {
    display: flex;
    align-items: center;
    gap: 0.6rem;
  }
  .seconds {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 6.5rem;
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
