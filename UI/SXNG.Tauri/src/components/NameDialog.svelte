<script lang="ts">
  import { app } from "../store.svelte";
  import Dialog from "./Dialog.svelte";
  let {
    title,
    value,
    confirm,
    onsubmit,
    onclose,
  }: {
    title: string;
    value: string;
    confirm: string;
    onsubmit: (name: string) => void;
    onclose: () => void;
  } = $props();
  const NAME_LIMIT = 40;
  const t = app.t;
  let name = $derived(value);
</script>

<Dialog label={title} {onclose}>
  <form
    onsubmit={(event) => {
      event.preventDefault();
      if (!name.trim()) return;
      onsubmit(name.trim());
      onclose();
    }}
  >
    <h2>{title}</h2>
    <input
      class="input"
      data-initial
      aria-label={t("Nombre del perfil", "Profile name")}
      maxlength={NAME_LIMIT}
      spellcheck="false"
      autocomplete="off"
      bind:value={name}
      onfocus={(event) => event.currentTarget.select()}
    />
    <div class="actions">
      <button type="button" class="button ghost" onclick={onclose}
        >{t("Cancelar", "Cancel")}</button
      >
      <button class="button primary" disabled={!name.trim()}>{confirm}</button>
    </div>
  </form>
</Dialog>

<style>
  form {
    display: grid;
    gap: 1.1rem;
    padding: 1.6rem;
  }
  .input:focus {
    border-color: var(--accent);
    outline: none;
  }
  .actions {
    justify-content: flex-end;
    margin-top: 0.3rem;
  }
</style>
