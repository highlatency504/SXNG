import type {
  ControlSettings,
  KeyTarget,
  PadButton,
  PadFamily,
  StickSettings,
  TriggerSettings,
} from "./types";

export const PAD_BUTTONS: readonly PadButton[] = [
  "a",
  "b",
  "x",
  "y",
  "leftBumper",
  "rightBumper",
  "leftTrigger",
  "rightTrigger",
  "view",
  "menu",
  "leftStick",
  "rightStick",
  "up",
  "down",
  "left",
  "right",
];

export const MOVEMENT = [
  "moveUp",
  "moveDown",
  "moveLeft",
  "moveRight",
] as const satisfies readonly KeyTarget[];
const KEY_TARGETS: readonly KeyTarget[] = [...PAD_BUTTONS, ...MOVEMENT];

export const BUTTON_GROUPS: {
  es: string;
  en: string;
  buttons: PadButton[];
}[] = [
  { es: "Acción", en: "Action", buttons: ["a", "b", "x", "y"] },
  {
    es: "Superiores y gatillos",
    en: "Bumpers and triggers",
    buttons: ["leftBumper", "rightBumper", "leftTrigger", "rightTrigger"],
  },
  { es: "Cruceta", en: "D-pad", buttons: ["up", "down", "left", "right"] },
  {
    es: "Sticks y centro",
    en: "Sticks and center",
    buttons: ["leftStick", "rightStick", "view", "menu"],
  },
];

export interface Vector {
  x: number;
  y: number;
}
export interface PadState {
  buttons: Record<PadButton, number>;
  leftStick: Vector;
  rightStick: Vector;
}

const EXPONENTS = { linear: 1, precise: 1.8, fast: 0.6 };
const clamp = (value: number) => Math.min(1, Math.max(0, value));

export function idle(): PadState {
  return {
    buttons: Object.fromEntries(
      PAD_BUTTONS.map((button) => [button, 0]),
    ) as Record<PadButton, number>,
    leftStick: { x: 0, y: 0 },
    rightStick: { x: 0, y: 0 },
  };
}

export function stickResponse(distance: number, settings: StickSettings) {
  const inner = settings.deadZone / 100;
  const outer = settings.outerZone / 100;
  return clamp((distance - inner) / (outer - inner)) ** EXPONENTS[settings.curve];
}

export function stickOutput(input: Vector, settings: StickSettings): Vector {
  const distance = Math.hypot(input.x, input.y);
  if (!distance) return { x: 0, y: 0 };
  const scale = stickResponse(distance, settings) / distance;
  return {
    x: input.x * scale * (settings.invertX ? -1 : 1),
    y: input.y * scale * (settings.invertY ? -1 : 1),
  };
}

export function triggerOutput(value: number, settings: TriggerSettings) {
  return clamp(
    (value * 100 - settings.start) / (settings.end - settings.start),
  );
}

export function buttonSource(settings: ControlSettings, target: PadButton) {
  const source = settings.buttons[target];
  return source === undefined ? target : source;
}

function rebind<K extends string, V>(
  map: Partial<Record<K, V | null>>,
  order: readonly K[],
  current: (key: K) => V | null,
  target: K,
  value: V | null,
) {
  const owner =
    value === null
      ? undefined
      : order.find((key) => key !== target && current(key) === value);
  const next: Partial<Record<K, V | null>> = { ...map };
  next[target] = value;
  if (owner) next[owner] = current(target);
  return { map: next, owner };
}

export function assignButton(
  settings: ControlSettings,
  target: PadButton,
  source: PadButton | null,
) {
  return rebind(
    settings.buttons,
    PAD_BUTTONS,
    (button) => buttonSource(settings, button),
    target,
    source,
  );
}

export function assignKey(
  settings: ControlSettings,
  target: KeyTarget,
  code: string | null,
) {
  return rebind(
    settings.keys,
    KEY_TARGETS,
    (key) => settings.keys[key] ?? null,
    target,
    code,
  );
}

export function applyControls(
  input: PadState,
  settings: ControlSettings,
): PadState {
  const output = idle();
  for (const target of PAD_BUTTONS) {
    const source = buttonSource(settings, target);
    if (source) output.buttons[target] = input.buttons[source];
  }
  output.buttons.leftTrigger = triggerOutput(
    output.buttons.leftTrigger,
    settings.leftTrigger,
  );
  output.buttons.rightTrigger = triggerOutput(
    output.buttons.rightTrigger,
    settings.rightTrigger,
  );
  const [left, right] = settings.swapSticks
    ? [input.rightStick, input.leftStick]
    : [input.leftStick, input.rightStick];
  output.leftStick = stickOutput(left, settings.leftStick);
  output.rightStick = stickOutput(right, settings.rightStick);
  return output;
}

const NAMES: Record<PadFamily, Record<PadButton, string>> = {
  xbox: {
    a: "A",
    b: "B",
    x: "X",
    y: "Y",
    leftBumper: "LB",
    rightBumper: "RB",
    leftTrigger: "LT",
    rightTrigger: "RT",
    view: "View",
    menu: "Menu",
    leftStick: "LS",
    rightStick: "RS",
    up: "↑",
    down: "↓",
    left: "←",
    right: "→",
  },
  playstation: {
    a: "✕",
    b: "○",
    x: "□",
    y: "△",
    leftBumper: "L1",
    rightBumper: "R1",
    leftTrigger: "L2",
    rightTrigger: "R2",
    view: "Create",
    menu: "Options",
    leftStick: "L3",
    rightStick: "R3",
    up: "↑",
    down: "↓",
    left: "←",
    right: "→",
  },
  nintendo: {
    a: "B",
    b: "A",
    x: "Y",
    y: "X",
    leftBumper: "L",
    rightBumper: "R",
    leftTrigger: "ZL",
    rightTrigger: "ZR",
    view: "−",
    menu: "+",
    leftStick: "LS",
    rightStick: "RS",
    up: "↑",
    down: "↓",
    left: "←",
    right: "→",
  },
};

export function buttonName(button: PadButton, family: PadFamily) {
  return NAMES[family][button];
}

export const DESCRIPTIONS: Record<KeyTarget, [string, string]> = {
  a: ["Botón inferior", "Bottom button"],
  b: ["Botón derecho", "Right button"],
  x: ["Botón izquierdo", "Left button"],
  y: ["Botón superior", "Top button"],
  leftBumper: ["Superior izquierdo", "Left bumper"],
  rightBumper: ["Superior derecho", "Right bumper"],
  leftTrigger: ["Gatillo izquierdo", "Left trigger"],
  rightTrigger: ["Gatillo derecho", "Right trigger"],
  view: ["Vista", "View"],
  menu: ["Menú", "Menu"],
  leftStick: ["Pulsar stick izquierdo", "Left stick press"],
  rightStick: ["Pulsar stick derecho", "Right stick press"],
  up: ["Cruceta arriba", "D-pad up"],
  down: ["Cruceta abajo", "D-pad down"],
  left: ["Cruceta izquierda", "D-pad left"],
  right: ["Cruceta derecha", "D-pad right"],
  moveUp: ["Stick izquierdo arriba", "Left stick up"],
  moveDown: ["Stick izquierdo abajo", "Left stick down"],
  moveLeft: ["Stick izquierdo a la izquierda", "Left stick left"],
  moveRight: ["Stick izquierdo a la derecha", "Left stick right"],
};

const KEYS: Record<string, [string, string]> = {
  Space: ["Espacio", "Space"],
  Enter: ["Intro", "Enter"],
  Escape: ["Esc", "Esc"],
  Tab: ["Tab", "Tab"],
  Backspace: ["Retroceso", "Backspace"],
  CapsLock: ["Bloq Mayús", "Caps Lock"],
  ShiftLeft: ["Mayús izq.", "Left Shift"],
  ShiftRight: ["Mayús der.", "Right Shift"],
  ControlLeft: ["Ctrl izq.", "Left Ctrl"],
  ControlRight: ["Ctrl der.", "Right Ctrl"],
  AltLeft: ["Alt", "Alt"],
  AltRight: ["Alt Gr", "Right Alt"],
  ArrowUp: ["↑", "↑"],
  ArrowDown: ["↓", "↓"],
  ArrowLeft: ["←", "←"],
  ArrowRight: ["→", "→"],
  PageUp: ["Re Pág", "Page Up"],
  PageDown: ["Av Pág", "Page Down"],
  Home: ["Inicio", "Home"],
  End: ["Fin", "End"],
  Insert: ["Insert", "Insert"],
  Mouse0: ["Clic izquierdo", "Left click"],
  Mouse1: ["Clic central", "Middle click"],
  Mouse2: ["Clic derecho", "Right click"],
  Mouse3: ["Ratón 4", "Mouse 4"],
  Mouse4: ["Ratón 5", "Mouse 5"],
  WheelUp: ["Rueda arriba", "Wheel up"],
  WheelDown: ["Rueda abajo", "Wheel down"],
};

let layout: ReadonlyMap<string, string> | undefined;

export async function loadKeyboardLayout() {
  const keyboard = (
    navigator as Navigator & {
      keyboard?: { getLayoutMap(): Promise<ReadonlyMap<string, string>> };
    }
  ).keyboard;
  layout ??= await keyboard?.getLayoutMap().catch(() => undefined);
}

export function keyName(code: string, t: (es: string, en: string) => string) {
  const known = KEYS[code];
  if (known) return t(...known);
  const printed = layout?.get(code);
  if (printed) return printed.toUpperCase();
  if (code.startsWith("Numpad")) return `Num ${code.slice(6)}`;
  return code.replace(/^(Key|Digit)/, "");
}
