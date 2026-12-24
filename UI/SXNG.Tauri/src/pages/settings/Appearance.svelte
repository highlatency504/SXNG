<script lang="ts">
  import Setting from "../../components/Setting.svelte";
  import Toggle from "../../components/Toggle.svelte";
  import { app } from "../../store.svelte";
  const t = app.t;
  const scales = [80, 90, 100, 110, 120, 130];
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

<div class="themes" role="group" aria-label={t("Tema", "Theme")}>
  {#each themes as theme (theme.glass)}
    <button
      class="theme"
      aria-pressed={app.preferences.UseGlass === theme.glass}
      onclick={() => void app.save({ UseGlass: theme.glass })}
    >
      <span class={["sample", { glass: theme.glass }]} aria-hidden="true"
        ><i class="top"></i><i class="pane"></i><i class="pane small"></i></span
      >
      <strong>{theme.name}</strong>
      <small>{theme.detail}</small>
    </button>
  {/each}
</div>

<div class="panel">
  <Toggle
    label={t("Ambiente con la portada", "Artwork ambience")}
    help={t(
      "El último título tiñe el fondo de toda la aplicación. Solo en el tema Glass.",
      "The latest title tints the whole application background. Glass theme only.",
    )}
    checked={app.preferences.AmbientArtwork}
    onchange={(AmbientArtwork) => void app.save({ AmbientArtwork })}
  />
  <Toggle
    label={t("Animaciones", "Animations")}
    checked={app.preferences.Animations}
    onchange={(Animations) => void app.save({ Animations })}
  />
  <Setting label={t("Tamaño de la interfaz", "Interface size")}>
    <div
      class="segmented"
      role="group"
      aria-label={t("Tamaño de la interfaz", "Interface size")}
    >
      {#each scales as scale (scale)}
        <button
          aria-pressed={app.preferences.InterfaceScale === scale}
          onclick={() => void app.save({ InterfaceScale: scale })}
          >{scale}%</button
        >
      {/each}
    </div>
  </Setting>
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
      radial-gradient(9rem 7rem at 82% 8%, #22e3dd80, transparent),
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
  .sample.glass i {
    border-color: #ffffff40;
    background: linear-gradient(150deg, #ffffff38, #ffffff12);
  }
</style>
