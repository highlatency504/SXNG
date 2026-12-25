<script lang="ts">
  import { app, type Confirmation } from "../store.svelte";
  import Dialog from "./Dialog.svelte";
  let { request }: { request: Confirmation } = $props();
</script>

<Dialog
  label={request.title}
  onclose={() => {
    if (app.confirmation === request) app.confirmation = null;
  }}
>
  <div class="copy">
    <h2>{request.title}</h2>
    <p>{request.body}</p>
    <div class="actions">
      <button
        class="button ghost"
        data-initial
        onclick={() => (app.confirmation = null)}
        >{app.t("Volver", "Go back")}</button
      >
      <button
        class={["button", request.danger ? "danger" : "primary"]}
        onclick={() => {
          const { run } = request;
          app.confirmation = null;
          run();
        }}>{request.confirm}</button
      >
    </div>
  </div>
</Dialog>

<style>
  .copy {
    padding: 1.6rem;
  }
  p {
    margin: 0.7rem 0 1.5rem;
    color: var(--text-2);
    line-height: 1.55;
  }
  .actions {
    justify-content: flex-end;
  }
</style>
