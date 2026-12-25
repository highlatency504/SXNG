<script lang="ts">
  import { app } from "../store.svelte";
  import Icon from "./Icon.svelte";
  const t = app.t;
</script>

<section class="welcome">
  <div class="slashes" aria-hidden="true"><i></i><i></i><i></i></div>
  <h1>{t("Añade tu primer título", "Add your first title")}</h1>
  <p>
    {t(
      "Elige la carpeta donde guardas tus instalaciones, o arrástrala hasta aquí. SXNG lee los datos y las carátulas sin modificar ningún archivo.",
      "Choose the folder that holds your installations, or drag it here. SXNG reads the data and artwork without changing any file.",
    )}
  </p>
  <div class="actions">
    <button
      class="button primary large"
      data-initial
      disabled={app.busy}
      onclick={() => app.add(true)}
      ><Icon name="folder" />{t("Elegir carpeta", "Choose folder")}</button
    >
    <button
      class="button ghost large"
      disabled={app.busy}
      onclick={() => app.add(false)}
      ><Icon name="file" />{t("Elegir ejecutable", "Choose executable")}</button
    >
  </div>
</section>

<style>
  .welcome {
    position: relative;
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: flex-start;
    min-height: calc(100dvh - 11rem);
    max-width: 44rem;
  }
  h1 {
    font-size: clamp(2.6rem, 4.6vw, 4rem);
    letter-spacing: -0.035em;
    line-height: 1;
  }
  p {
    margin: 1.2rem 0 2rem;
    max-width: 36rem;
    font-size: 1.1rem;
    line-height: 1.55;
    color: var(--text-2);
  }
  .slashes {
    position: fixed;
    inset: 0 0 0 auto;
    z-index: -1;
    width: 46vw;
    overflow: hidden;
    mask-image: linear-gradient(#000 40%, transparent);
  }
  i {
    position: absolute;
    top: -10%;
    height: 130%;
    transform: skewX(-24deg);
    background: linear-gradient(var(--accent), transparent 85%);
  }
  i:nth-child(1) {
    left: 38%;
    width: 13vw;
    opacity: 0.85;
  }
  i:nth-child(2) {
    left: 72%;
    width: 5vw;
    opacity: 0.4;
  }
  i:nth-child(3) {
    left: 88%;
    width: 2vw;
    opacity: 0.22;
  }
  @container page (max-width: 68rem) {
    .slashes {
      opacity: 0.35;
    }
  }
</style>
