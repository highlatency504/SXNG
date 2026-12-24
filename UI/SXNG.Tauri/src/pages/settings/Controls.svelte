<script lang="ts">
  import ButtonDialog from "../../components/ButtonDialog.svelte";
  import Icon from "../../components/Icon.svelte";
  import KeyDialog from "../../components/KeyDialog.svelte";
  import PadDiagram from "../../components/PadDiagram.svelte";
  import PadGlyph from "../../components/PadGlyph.svelte";
  import PresetBar from "../../components/PresetBar.svelte";
  import Setting from "../../components/Setting.svelte";
  import Slider from "../../components/Slider.svelte";
  import StickEditor from "../../components/StickEditor.svelte";
  import Toggle from "../../components/Toggle.svelte";
  import {
    BUTTON_GROUPS,
    DESCRIPTIONS,
    MOVEMENT,
    applyControls,
    assignButton,
    assignKey,
    buttonSource,
    keyName,
    loadKeyboardLayout,
  } from "../../controls";
  import { pads } from "../../pad.svelte";
  import { controlPresets } from "../../presets.svelte";
  import { app } from "../../store.svelte";
  import type {
    ButtonPrompts,
    KeyTarget,
    PadButton,
    TriggerSettings,
  } from "../../types";

  type Tab = "buttons" | "sticks" | "triggers" | "keyboard";
  const t = app.t;
  const tabs: [Tab, string, string][] = [
    ["buttons", "Botones", "Buttons"],
    ["sticks", "Sticks", "Sticks"],
    ["triggers", "Gatillos y vibración", "Triggers and vibration"],
    ["keyboard", "Teclado y ratón", "Keyboard and mouse"],
  ];
  const sides = [
    ["leftTrigger", "Gatillo izquierdo", "Left trigger"],
    ["rightTrigger", "Gatillo derecho", "Right trigger"],
  ] as const;
  let tab = $state<Tab>("buttons");
  let highlight = $state<PadButton | null>(null);
  let button = $state<PadButton | null>(null);
  let key = $state<KeyTarget | null>(null);
  let layout = $state(0);
  let settings = $derived(controlPresets.current?.settings);
  let initial = $derived(controlPresets.state?.initial);
  let output = $derived(
    settings ? applyControls(pads.state, settings) : pads.state,
  );
  let family = $derived(
    app.preferences.ButtonPrompts === "auto"
      ? (pads.info?.family ?? "xbox")
      : app.preferences.ButtonPrompts,
  );

  $effect(() => pads.watch());
  $effect(() => {
    void loadKeyboardLayout().then(() => (layout += 1));
  });

  function swapped(owner: KeyTarget | undefined) {
    if (!owner) return;
    app.toast({
      tone: "info",
      text: t(
        `Intercambiado con «${DESCRIPTIONS[owner][0]}»`,
        `Swapped with “${DESCRIPTIONS[owner][1]}”`,
      ),
    });
  }
  function setButton(target: PadButton, source: PadButton | null) {
    if (!settings) return;
    const { map, owner } = assignButton(settings, target, source);
    controlPresets.edit({ buttons: map });
    swapped(owner);
  }
  function setKey(target: KeyTarget, code: string | null) {
    if (!settings) return;
    const { map, owner } = assignKey(settings, target, code);
    controlPresets.edit({ keys: map });
    swapped(owner);
  }
  function setTrigger(
    side: (typeof sides)[number][0],
    change: Partial<TriggerSettings>,
  ) {
    if (settings)
      controlPresets.edit({ [side]: { ...settings[side], ...change } });
  }
  function printed(code: string | null | undefined) {
    void layout;
    return code ? keyName(code, t) : t("Sin asignar", "Unassigned");
  }
  function escape(event: KeyboardEvent) {
    if (!pads.exclusive || event.key !== "Escape") return;
    event.preventDefault();
    event.stopImmediatePropagation();
    pads.exclusive = false;
  }
</script>

<svelte:window onkeydowncapture={escape} />

{#snippet binding(target: KeyTarget, name: string, unassigned: boolean, changed: boolean, open: () => void)}
  {const pad = $derived(target.startsWith("move") ? null : (target as PadButton))}
  <button
    class={["binding", { unassigned, live: pad && output.buttons[pad] > 0.5 }]}
    onclick={open}
    onpointerenter={() => (highlight = pad ?? "leftStick")}
    onpointerleave={() => (highlight = null)}
    onfocus={() => (highlight = pad ?? "leftStick")}
    onblur={() => (highlight = null)}
  >
    <PadGlyph button={target} />
    <span class="name">{t(...DESCRIPTIONS[target])}</span>
    <span class={["value", { changed }]}>{name}</span>
  </button>
{/snippet}

<div class="notice">
  <Icon name="info" /><span
    >{t(
      "El motor todavía no lee mando, teclado ni ratón. Puedes preparar y probar tus perfiles aquí; no cambian el juego hasta entonces.",
      "The engine does not read controllers, keyboard or mouse yet. You can prepare and test profiles here; they do not affect games until then.",
    )}</span
  >
</div>

<PresetBar library={controlPresets} />

{#if settings && initial}
  <div class="bench">
    <section class="panel preview">
      <header>
        <Icon name="gamepad" tone="duotone" size={22} />
        <strong
          >{pads.info?.name ??
            t("Ningún mando conectado", "No controller connected")}</strong
        >
        {#if pads.info && !pads.info.standard}<span class="muted"
            >{t("Disposición no estándar", "Non-standard layout")}</span
          >{/if}
      </header>
      <PadDiagram
        state={output}
        {family}
        {highlight}
        label={t("Estado del mando", "Controller state")}
      />
      {#if pads.info}
        <div class="test">
          <button
            class={["button", pads.exclusive ? "primary" : "ghost"]}
            onclick={() => (pads.exclusive = !pads.exclusive)}
            >{pads.exclusive
              ? t("Terminar prueba", "End test")
              : t("Probar el mando", "Test controller")}</button
          >
          <small
            >{pads.exclusive
              ? t(
                  "El mando no mueve el menú. Mantén el botón derecho o pulsa Esc para salir.",
                  "The controller does not move the menu. Hold the right button or press Esc to leave.",
                )
              : t(
                  "Pulsa todos los botones sin salir de esta página.",
                  "Press every button without leaving this page.",
                )}</small
          >
        </div>
      {:else}
        <small
          >{t(
            "Conecta un mando y pulsa cualquier botón para verlo en vivo.",
            "Connect a controller and press any button to see it live.",
          )}</small
        >
      {/if}
    </section>

    <section class="panel editor">
      <div class="segmented" role="tablist">
        {#each tabs as [id, es, en] (id)}
          <button
            role="tab"
            aria-selected={tab === id}
            onclick={() => (tab = id)}>{t(es, en)}</button
          >
        {/each}
      </div>

      {#if tab === "buttons"}
        {#each BUTTON_GROUPS as group (group.en)}
          <h3>{t(group.es, group.en)}</h3>
          <div class="bindings">
            {#each group.buttons as target (target)}
              {const source = $derived(buttonSource(settings, target))}
              <button
                class={[
                  "binding",
                  { unassigned: !source, live: output.buttons[target] > 0.5 },
                ]}
                onclick={() => (button = target)}
                onpointerenter={() => (highlight = target)}
                onpointerleave={() => (highlight = null)}
                onfocus={() => (highlight = target)}
                onblur={() => (highlight = null)}
              >
                <PadGlyph button={target} />
                <span class="name">{t(...DESCRIPTIONS[target])}</span>
                {#if source === null}<span class="value"
                    >{t("Sin asignar", "Unassigned")}</span
                  >
                {:else if source !== target}<Icon
                    name="back"
                    size={15}
                  /><PadGlyph button={source} />
                {:else}<Icon name="chevron" size={14} />{/if}
              </button>
            {/each}
          </div>
        {/each}
      {:else if tab === "sticks"}
        <Toggle
          label={t("Intercambiar los sticks", "Swap the sticks")}
          checked={settings.swapSticks}
          onchange={(swapSticks) => controlPresets.edit({ swapSticks })}
        />
        <StickEditor
          title={t("Stick izquierdo", "Left stick")}
          settings={settings.leftStick}
          initial={initial.leftStick}
          input={settings.swapSticks
            ? pads.state.rightStick
            : pads.state.leftStick}
          onchange={(leftStick) => controlPresets.edit({ leftStick })}
        />
        <StickEditor
          title={t("Stick derecho", "Right stick")}
          settings={settings.rightStick}
          initial={initial.rightStick}
          input={settings.swapSticks
            ? pads.state.leftStick
            : pads.state.rightStick}
          onchange={(rightStick) => controlPresets.edit({ rightStick })}
        />
      {:else if tab === "triggers"}
        {#each sides as [side, es, en] (side)}
          {const source = $derived(buttonSource(settings, side))}
          {const raw = $derived(source ? pads.state.buttons[source] : 0)}
          <h3>{t(es, en)}</h3>
          <div
            class="travel"
            role="img"
            aria-label={t(
              `Recorrido ${Math.round(output.buttons[side] * 100)} %`,
              `Travel ${Math.round(output.buttons[side] * 100)}%`,
            )}
          >
            <span
              class="active"
              style:left={`${settings[side].start}%`}
              style:right={`${100 - settings[side].end}%`}
            ></span>
            <span
              class="amount"
              style:transform={`scaleX(${output.buttons[side]})`}
              style:left={`${settings[side].start}%`}
              style:right={`${100 - settings[side].end}%`}
            ></span>
            <span class="needle" style:left={`${raw * 100}%`}></span>
          </div>
          <Slider
            label={t("Empieza a contar en", "Starts at")}
            value={settings[side].start}
            initial={initial[side].start}
            min={0}
            max={50}
            oninput={(start) => setTrigger(side, { start })}
          />
          <Slider
            label={t("A fondo en", "Fully pressed at")}
            value={settings[side].end}
            initial={initial[side].end}
            min={60}
            max={100}
            oninput={(end) => setTrigger(side, { end })}
          />
        {/each}
        <h3>{t("Vibración", "Vibration")}</h3>
        {#each [["grips", "Empuñaduras", "Grips"], ["triggers", "Gatillos", "Triggers"]] as const as [motor, es, en] (motor)}
          {const supported = $derived(pads.info?.[motor] ?? false)}
          <div class="motor">
            <Slider
              label={t(es, en)}
              value={settings.vibration[motor]}
              initial={initial.vibration[motor]}
              min={0}
              max={100}
              step={5}
              oninput={(value) =>
                controlPresets.edit({
                  vibration: { ...settings.vibration, [motor]: value },
                })}
            />
            <button
              class="button ghost"
              disabled={!supported || !settings.vibration[motor]}
              title={supported || !pads.info
                ? undefined
                : t(
                    "Este mando no lo ofrece aquí",
                    "This controller does not offer it here",
                  )}
              onclick={() =>
                void app.task(() =>
                  pads.vibrate(motor, settings.vibration[motor]),
                )}
              ><Icon name="vibrate" size={16} />{t("Probar", "Test")}</button
            >
          </div>
        {/each}
      {:else}
        <h3>{t("Movimiento", "Movement")}</h3>
        <div class="bindings">
          {#each MOVEMENT as target (target)}
            {const code = $derived(settings.keys[target])}
            {@render binding(
              target,
              printed(code),
              !code,
              code !== initial.keys[target],
              () => (key = target),
            )}
          {/each}
        </div>
        {#each BUTTON_GROUPS as group (group.en)}
          <h3>{t(group.es, group.en)}</h3>
          <div class="bindings">
            {#each group.buttons as target (target)}
              {const code = $derived(settings.keys[target])}
              {@render binding(
                target,
                printed(code),
                !code,
                code !== initial.keys[target],
                () => (key = target),
              )}
            {/each}
          </div>
        {/each}
        <h3>{t("Ratón como stick derecho", "Mouse as right stick")}</h3>
        <Slider
          label={t("Sensibilidad", "Sensitivity")}
          value={settings.mouse.sensitivity}
          initial={initial.mouse.sensitivity}
          min={10}
          max={400}
          step={5}
          oninput={(sensitivity) =>
            controlPresets.edit({ mouse: { ...settings.mouse, sensitivity } })}
        />
        <Toggle
          label={t("Invertir eje vertical", "Invert vertical axis")}
          checked={settings.mouse.invertY}
          onchange={(invertY) =>
            controlPresets.edit({ mouse: { ...settings.mouse, invertY } })}
        />
      {/if}
    </section>
  </div>
{/if}

<h3 class="group">{t("Mando en SXNG", "Controller in SXNG")}</h3>
<div class="panel">
  <Setting
    label={t("Iconos de los botones", "Button icons")}
    help={t(
      "Se ajustan solos al mando conectado si eliges Automático.",
      "Automatic follows the connected controller.",
    )}
  >
    <select
      aria-label={t("Iconos de los botones", "Button icons")}
      value={app.preferences.ButtonPrompts}
      onchange={(event) =>
        void app.save({
          ButtonPrompts: event.currentTarget.value as ButtonPrompts,
        })}
    >
      <option value="auto">{t("Automático", "Automatic")}</option>
      <option value="xbox">Xbox</option>
      <option value="playstation">PlayStation</option>
      <option value="nintendo">Nintendo</option>
    </select>
  </Setting>
  <Toggle
    label={t(
      "Entrar en modo mando al conectarlo",
      "Enter controller mode when connected",
    )}
    help={t(
      "Pantalla completa, textos más grandes y ayuda de botones.",
      "Full screen, larger text and button hints.",
    )}
    checked={app.preferences.ControllerOnConnect}
    onchange={(ControllerOnConnect) => void app.save({ ControllerOnConnect })}
  />
</div>

{#if button && settings}
  {const target = $derived(button)}
  <ButtonDialog
    {target}
    source={buttonSource(settings, target)}
    onselect={(source) => setButton(target, source)}
    onclose={() => (button = null)}
  />
{/if}
{#if key}
  {const target = $derived(key)}
  <KeyDialog
    {target}
    onselect={(code) => setKey(target, code)}
    onclose={() => (key = null)}
  />
{/if}

<style>
  .notice {
    margin: 0;
    border-color: var(--pane-line);
    background: var(--pane);
    backdrop-filter: var(--blur);
    color: var(--text-2);
  }
  .notice :global(svg) {
    color: var(--accent);
  }
  .bench {
    display: grid;
    grid-template-columns: minmax(20rem, 5fr) minmax(0, 7fr);
    gap: 1.1rem;
    align-items: start;
  }
  .preview {
    position: sticky;
    top: 5.6rem;
    display: grid;
    gap: 1.1rem;
    padding-block: 1.3rem !important;
  }
  .preview header {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    min-width: 0;
  }
  .preview header :global(svg) {
    color: var(--accent);
  }
  .preview small {
    color: var(--text-2);
    line-height: 1.45;
  }
  .test {
    display: flex;
    align-items: center;
    gap: 1rem;
  }
  .test .button {
    flex-shrink: 0;
  }
  .editor {
    container-type: inline-size;
    padding-block: 1.3rem !important;
  }
  .editor .segmented {
    flex-wrap: wrap;
    margin-bottom: 0.4rem;
  }
  .editor h3 {
    margin: 1.3rem 0 0.6rem;
    font-family: var(--font-display);
    font-size: 1.08rem;
  }
  .bindings {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(17rem, 1fr));
    gap: 0.45rem;
  }
  .binding {
    display: flex;
    align-items: center;
    gap: 0.7rem;
    min-height: 2.9rem;
    padding: 0 0.8rem;
    border: 1px solid var(--line);
    border-radius: 0.65rem;
    background: var(--field);
    text-align: left;
  }
  .binding:hover {
    border-color: var(--line-3);
  }
  .binding.live {
    border-color: var(--accent);
    background: color-mix(in srgb, var(--accent) 16%, transparent);
  }
  .binding > :global(svg) {
    color: var(--text-3);
  }
  .name {
    flex: 1;
    min-width: 0;
  }
  .value {
    color: var(--text-3);
    font-weight: 600;
  }
  .value.changed {
    color: var(--accent);
  }
  .unassigned .value {
    color: var(--warn);
  }
  .travel {
    position: relative;
    height: 1.1rem;
    margin: 0.4rem 0 0.3rem;
    border: 1px solid var(--line-2);
    border-radius: 0.35rem;
    background: var(--field);
    overflow: hidden;
  }
  .travel span {
    position: absolute;
    inset-block: 0;
  }
  .active {
    background: var(--selected);
  }
  .amount {
    background: var(--accent);
    transform-origin: left;
  }
  .needle {
    width: 2px;
    margin-left: -1px;
    background: #fff;
  }
  .motor {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: 1rem;
  }
  @container content (max-width: 60rem) {
    .bench {
      grid-template-columns: minmax(0, 1fr);
    }
    .preview {
      position: static;
      justify-items: center;
    }
    .preview :global(svg[role="img"]) {
      max-width: 30rem;
    }
  }
</style>
