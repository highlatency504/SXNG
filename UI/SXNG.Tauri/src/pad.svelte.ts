import { PAD_BUTTONS, idle, type PadState } from "./controls";
import type { PadButton, PadFamily } from "./types";

const PRESS_THRESHOLD = 0.5;
const EXIT_BUTTON = 1;
const EXIT_HOLD = 900;
const VENDORS: Record<string, PadFamily> = {
  "054c": "playstation",
  "057e": "nintendo",
};

type Actuator = GamepadHapticActuator & { effects?: readonly string[] };

export interface PadInfo {
  index: number;
  name: string;
  family: PadFamily;
  standard: boolean;
  grips: boolean;
  triggers: boolean;
}

function describe(pad: Gamepad): PadInfo {
  const vendor = /vendor:\s*([0-9a-f]{4})/i.exec(pad.id)?.[1]?.toLowerCase();
  const effects = (pad.vibrationActuator as Actuator | null)?.effects;
  const name = pad.id.replace(/\s*\((?:XInput )?STANDARD GAMEPAD.*$/i, "").trim();
  return {
    index: pad.index,
    name: name || pad.id,
    family: (vendor && VENDORS[vendor]) || "xbox",
    standard: pad.mapping === "standard",
    grips: effects
      ? effects.includes("dual-rumble")
      : Boolean(pad.vibrationActuator),
    triggers: effects?.includes("trigger-rumble") ?? false,
  };
}

function read(pad: Gamepad): PadState {
  const state = idle();
  PAD_BUTTONS.forEach((button, index) => {
    state.buttons[button] = pad.buttons[index]?.value ?? 0;
  });
  const [leftX = 0, leftY = 0, rightX = 0, rightY = 0] = pad.axes;
  state.leftStick = { x: leftX, y: leftY };
  state.rightStick = { x: rightX, y: rightY };
  return state;
}

class PadMonitor {
  info = $state.raw<PadInfo | null>(null);
  state = $state.raw<PadState>(idle());
  exclusive = $state(false);

  #watchers = 0;
  #timestamp = -1;
  #identity = "";
  #capture: ((button: PadButton) => void) | null = null;
  #armed = false;
  #exitSince = 0;

  get suspended() {
    return this.exclusive || this.#capture !== null;
  }

  watch() {
    this.#watchers += 1;
    this.#timestamp = -1;
    return () => {
      this.#watchers -= 1;
      this.exclusive = false;
    };
  }

  capture(handler: (button: PadButton) => void) {
    this.#capture = handler;
    this.#armed = false;
    return () => {
      if (this.#capture === handler) this.#capture = null;
    };
  }

  update(pad: Gamepad | undefined) {
    if (!pad) {
      if (this.info) {
        this.info = null;
        this.#identity = "";
        this.state = idle();
        this.exclusive = false;
      }
      return;
    }
    const identity = `${pad.index}:${pad.id}`;
    if (identity !== this.#identity) {
      this.#identity = identity;
      this.#timestamp = -1;
      this.info = describe(pad);
    }
    if (this.#capture) this.#detect(pad);
    if (this.exclusive) this.#holdToExit(pad);
    if (!this.#watchers || pad.timestamp === this.#timestamp) return;
    this.#timestamp = pad.timestamp;
    this.state = read(pad);
  }

  #holdToExit(pad: Gamepad) {
    if (!pad.buttons[EXIT_BUTTON]?.pressed) {
      this.#exitSince = 0;
      return;
    }
    this.#exitSince ||= performance.now();
    if (performance.now() - this.#exitSince < EXIT_HOLD) return;
    this.#exitSince = 0;
    this.exclusive = false;
  }

  #detect(pad: Gamepad) {
    const index = pad.buttons.findIndex(
      (button, position) =>
        position < PAD_BUTTONS.length && button.value > PRESS_THRESHOLD,
    );
    if (index < 0) this.#armed = true;
    else if (this.#armed) {
      const handler = this.#capture;
      this.#capture = null;
      handler?.(PAD_BUTTONS[index]);
    }
  }

  async vibrate(kind: "grips" | "triggers", strength: number) {
    const pad = this.info && navigator.getGamepads()[this.info.index];
    const actuator = pad?.vibrationActuator as Actuator | null | undefined;
    if (!actuator) return;
    const magnitude = strength / 100;
    await actuator.playEffect(
      (kind === "grips"
        ? "dual-rumble"
        : "trigger-rumble") as GamepadHapticEffectType,
      {
        duration: 420,
        ...(kind === "grips"
          ? { strongMagnitude: magnitude, weakMagnitude: magnitude }
          : { leftTrigger: magnitude, rightTrigger: magnitude }),
      } as GamepadEffectParameters,
    );
  }
}

export const pads = new PadMonitor();
