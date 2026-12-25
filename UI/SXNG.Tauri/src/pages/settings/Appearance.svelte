<script lang="ts">
  import { ACCENTS } from "../../accent";
  import { anchor } from "../../anchor";
  import Icon from "../../components/Icon.svelte";
  import Preference from "../../components/Preference.svelte";
  import Slider from "../../components/Slider.svelte";
  import { SETTINGS } from "../../settings";
  import { app } from "../../store.svelte";
  import type { Accent } from "../../types";
  const t = app.t;
  const scales = [80, 90, 100, 110, 120, 130];
  const accents: [Exclude<Accent, "artwork">, string, string][] = [
    ["aqua", "Aguamarina", "Aqua"],
    ["blue", "Azul", "Blue"],
    ["violet", "Violeta", "Violet"],
    ["pink", "Rosa", "Pink"],
    ["orange", "Naranja", "Orange"],
    ["lime", "Lima", "Lime"],
  ];
  let themes = $derived([
    {
      glass: true,
      name: "Glass",
      detail: t(
        "Superficies translúcidas iluminadas por la portada",
        "Translucent surfaces lit by the artwork",
      ),
    },
    {
      glass: false,
      name: t("Grafito", "Graphite"),
      detail: t(
        "Fondo opaco, sin desenfoque y más ligero",
        "Opaque background, no blur and lighter to draw",
      ),
    },
  ]);
</script>

<div
  class="themes"
  role="group"
  aria-label={t(...SETTINGS.theme.label)}
  {@attach anchor("theme")}
>
  {#each themes as theme (theme.glass)}
    <button
      class="theme"
      aria-pressed={app.preferences.UseGlass === theme.glass}
      onclick={() => app.save({ UseGlass: theme.glass })}
    >
      <span class={["sample", { glass: theme.glass }]} aria-hidden="true"
        ><i class="top"></i><i class="pane"></i><i class="pane small"></i><i
          class="mark"
        ></i></span
      >
      <strong>{theme.name}</strong>
      <small>{theme.detail}</small>
    </button>
  {/each}
</div>

<div class="panel">
  <Preference id="accent">
    {#snippet children(label)}
      <div class="accents" role="group" aria-label={label}>
        <button
          class="artwork-accent"
          aria-pressed={app.preferences.Accent === "artwork"}
          onclick={() => app.save({ Accent: "artwork" })}
          ><i></i>{t("De la portada", "From artwork")}</button
        >
        {#each accents as [id, es, en] (id)}
          <button
            class="swatch"
            aria-label={t(es, en)}
            title={t(es, en)}
            aria-pressed={app.preferences.Accent === id}
            style:--swatch={ACCENTS[id]}
            onclick={() => app.save({ Accent: id })}
            >{#if app.preferences.Accent === id}<Icon
                name="check"
                size={15}
              />{/if}</button
          >
        {/each}
      </div>
    {/snippet}
  </Preference>
</div>

<h3 class="group">{t("Fondo", "Background")}</h3>
<div class="panel">
  <Preference
    id="ambientArtwork"
    disabled={!app.preferences.UseGlass}
    help={app.preferences.UseGlass
      ? undefined
      : t("Disponible con el tema Glass.", "Available with the Glass theme.")}
  />
  <div class="row slider" {@attach anchor("ambientIntensity")}>
    <Slider
      label={t(...SETTINGS.ambientIntensity.label)}
      value={app.preferences.AmbientIntensity}
      initial={app.defaults.AmbientIntensity}
      min={20}
      max={140}
      step={5}
      disabled={!app.preferences.UseGlass || !app.preferences.AmbientArtwork}
      oninput={(AmbientIntensity) => app.save({ AmbientIntensity })}
    />
  </div>
</div>

<h3 class="group">{t("Interfaz", "Interface")}</h3>
<div class="panel">
  <Preference id="interfaceScale">
    {#snippet children(label)}
      <div class="segmented" role="group" aria-label={label}>
        {#each scales as scale (scale)}
          <button
            aria-pressed={app.preferences.InterfaceScale === scale}
            onclick={() => app.save({ InterfaceScale: scale })}>{scale}%</button
          >
        {/each}
      </div>
    {/snippet}
  </Preference>
  <Preference id="animations" />
</div>

<style>
  .themes {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(15rem, 1fr));
    gap: 1.1rem;
  }
  .theme {
    display: grid;
    gap: 0.25rem;
    padding: 0.8rem 0.8rem 1rem;
    border: 1px solid var(--pane-line);
    border-radius: 1.05rem;
    background: var(--pane);
    backdrop-filter: var(--blur);
    text-align: left;
  }
  .theme:hover {
    border-color: var(--line-3);
  }
  .theme[aria-pressed="true"] {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
  .theme strong {
    margin-top: 0.7rem;
    padding-inline: 0.3rem;
    font-family: var(--font-display);
    font-size: 1.05rem;
  }
  .theme small {
    padding-inline: 0.3rem;
    color: var(--text-2);
  }
  .sample {
    position: relative;
    display: block;
    height: 7.5rem;
    border-radius: 0.65rem;
    background: #16181b;
    overflow: hidden;
  }
  .sample.glass {
    background:
      radial-gradient(9rem 7rem at 82% 8%, color-mix(in srgb, var(--accent) 50%, transparent), transparent),
      radial-gradient(11rem 8rem at 12% 95%, #ff7a4d8c, transparent), #101a26;
  }
  .sample i {
    position: absolute;
    border: 1px solid #2f3439;
    border-radius: 0.4rem;
    background: #24282c;
  }
  .sample .top {
    inset: 0.6rem 0.7rem auto;
    height: 0.9rem;
  }
  .sample .pane {
    inset: 2.2rem 42% 0.7rem 0.7rem;
  }
  .sample .small {
    inset: 2.2rem 0.7rem 0.7rem 62%;
  }
  .sample .mark {
    inset: auto auto 1.3rem 1.3rem;
    width: 3.4rem;
    height: 0.95rem;
    border: 0;
    background: var(--accent);
    transform: skewX(-14deg);
  }
  .sample.glass i:not(.mark) {
    border-color: #ffffff40;
    background: linear-gradient(150deg, #ffffff38, #ffffff12);
  }
  .slider > :global(.field) {
    flex: 1;
    min-height: 0;
    padding: 0;
  }
  .accents {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.6rem;
  }
  .swatch,
  .artwork-accent {
    height: 2.2rem;
    border: 1px solid #ffffff2e;
    border-radius: 0.6rem;
  }
  .swatch {
    display: grid;
    place-items: center;
    width: 2.2rem;
    padding: 0;
    background: var(--swatch);
    color: #071013;
  }
  .swatch:hover {
    border-color: #ffffff8c;
  }
  .artwork-accent {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 0 0.9rem 0 0.6rem;
    background: var(--field);
    color: var(--text-2);
    font-size: 0.92rem;
    font-weight: 500;
  }
  .artwork-accent:hover {
    color: var(--text);
  }
  .artwork-accent i {
    width: 1.2rem;
    height: 1.2rem;
    border-radius: 50%;
    background: conic-gradient(
      from 210deg,
      #22e3dd,
      #6db3ff,
      #b59cff,
      #ff8ec0,
      #ffac5c,
      #b5e550,
      #22e3dd
    );
  }
  .accents [aria-pressed="true"] {
    outline: 2px solid var(--text);
    outline-offset: 2px;
    color: var(--text);
  }
  .accents .swatch[aria-pressed="true"] {
    color: #071013;
  }
  .accents :focus-visible {
    outline-color: var(--accent);
    outline-offset: 4px;
  }
</style>
