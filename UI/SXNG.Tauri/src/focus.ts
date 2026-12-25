import { app } from "./store.svelte";
import { gameTabs, navigation, settingsSections } from "./navigation";
import { pads } from "./pad.svelte";

const sections = navigation.map((item) => item.page);

type Direction = "up" | "down" | "left" | "right";
const FOCUSABLE =
  "button:not(:disabled), input:not(:disabled), select:not(:disabled), a[href], [tabindex='0']";
const REPEAT_DELAY = 380;
const REPEAT_INTERVAL = 110;
const STICK_THRESHOLD = 0.55;

function scope(): ParentNode {
  const dialogs = document.querySelectorAll<HTMLDialogElement>("dialog[open]");
  return (
    document.querySelector("[data-menu]") ??
    dialogs[dialogs.length - 1] ??
    document
  );
}

function candidates() {
  return Array.from(scope().querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (item) =>
      item.tabIndex >= 0 && item.checkVisibility({ visibilityProperty: true }),
  );
}

export function focusFirst() {
  const items = candidates();
  (
    items.find((item) => item.dataset.initial !== undefined) ??
    items.find((item) => item.closest("main, dialog, [data-menu]")) ??
    items[0]
  )?.focus();
}

function recoverFocus(game?: string) {
  requestAnimationFrame(() => {
    const current = document.activeElement;
    if (current && current !== document.body) return;
    const card = game
      ? candidates().find(
          (item) =>
            item.closest(".card, .entry")?.getAttribute("data-game") === game,
        )
      : undefined;
    if (card) {
      card.focus();
      card.scrollIntoView({ block: "nearest" });
    } else focusFirst();
  });
}

export function moveFocus(direction: Direction) {
  const items = candidates();
  const current = document.activeElement;
  if (!(current instanceof HTMLElement) || !items.includes(current)) {
    focusFirst();
    return;
  }
  if (
    current instanceof HTMLInputElement &&
    current.type === "range" &&
    (direction === "left" || direction === "right")
  ) {
    if (direction === "right") current.stepUp();
    else current.stepDown();
    current.dispatchEvent(new Event("input", { bubbles: true }));
    return;
  }
  const from = current.getBoundingClientRect();
  const horizontal = direction === "left" || direction === "right";
  const sign = direction === "right" || direction === "down" ? 1 : -1;
  let best: HTMLElement | undefined;
  let bestScore = Infinity;
  for (const item of items) {
    if (item === current) continue;
    const to = item.getBoundingClientRect();
    const forward = horizontal
      ? sign * (to.left + to.width / 2 - from.left - from.width / 2)
      : sign * (to.top + to.height / 2 - from.top - from.height / 2);
    const gap = horizontal
      ? sign > 0
        ? to.left - from.right
        : from.left - to.right
      : sign > 0
        ? to.top - from.bottom
        : from.top - to.bottom;
    if (forward <= 1 || gap < -4) continue;
    const overlap = horizontal
      ? Math.min(from.bottom, to.bottom) - Math.max(from.top, to.top)
      : Math.min(from.right, to.right) - Math.max(from.left, to.left);
    const drift = overlap > 0 ? 0 : -overlap;
    const center = horizontal
      ? Math.abs(to.top + to.height / 2 - from.top - from.height / 2)
      : Math.abs(to.left + to.width / 2 - from.left - from.width / 2);
    const score = Math.max(0, gap) + drift * 3 + center * 0.2;
    if (score < bestScore) {
      best = item;
      bestScore = score;
    }
  }
  best?.focus();
  best?.scrollIntoView({
    block: "nearest",
    inline: "nearest",
    behavior: app.preferences.Animations ? "smooth" : "auto",
  });
}

function activate(element: HTMLElement) {
  if (element instanceof HTMLSelectElement) {
    element.selectedIndex = (element.selectedIndex + 1) % element.length;
    element.dispatchEvent(new Event("change", { bubbles: true }));
  } else element.click();
}

function dismiss() {
  if (document.querySelector("[data-menu]")) {
    window.dispatchEvent(new CustomEvent("sxng:dismiss"));
    return;
  }
  const dialogs = document.querySelectorAll<HTMLDialogElement>("dialog[open]");
  const dialog = dialogs[dialogs.length - 1];
  if (dialog) dialog.close();
  else app.goBack();
}

function step(offset: number) {
  if (document.querySelector("dialog[open]")) return;
  const page = app.route.page === "game" ? "library" : app.route.page;
  const index = sections.indexOf(page);
  app.open(sections[(index + offset + sections.length) % sections.length]);
  requestAnimationFrame(focusFirst);
}

function stepWithin(offset: number) {
  if (document.querySelector("dialog[open]")) return;
  const { route } = app;
  const next = <T extends { id: string }>(items: T[], current: string) =>
    items[
      (items.findIndex((item) => item.id === current) + offset + items.length) %
        items.length
    ].id as T["id"];
  if (route.page === "settings")
    app.showSection(next(settingsSections, route.section));
  else if (route.page === "game") app.showTab(next(gameTabs, route.tab));
  else return;
  requestAnimationFrame(focusFirst);
}

function gameInFocus() {
  const id = document.activeElement
    ?.closest<HTMLElement>("[data-game]")
    ?.dataset.game;
  return id ? app.games.find((game) => game.Id === id) : app.current;
}

export function watchGamepads() {
  let frame = 0;
  let pressed: boolean[] = [];
  let held: Direction | null = null;
  let repeatAt = 0;

  function poll(timestamp: number) {
    frame = 0;
    const pad = Array.from(navigator.getGamepads()).find(
      (gamepad) => gamepad?.connected,
    );
    const { suspended } = pads;
    pads.update(pad ?? undefined);
    if (!pad) {
      pressed = [];
      held = null;
      return;
    }
    frame = requestAnimationFrame(poll);
    const buttons = pad.buttons.map((button) => button.pressed);
    if (!document.hasFocus() || suspended) {
      pressed = buttons;
      held = null;
      return;
    }
    const [x = 0, y = 0] = pad.axes;
    const direction: Direction | null =
      buttons[12] || y < -STICK_THRESHOLD
        ? "up"
        : buttons[13] || y > STICK_THRESHOLD
          ? "down"
          : buttons[14] || x < -STICK_THRESHOLD
            ? "left"
            : buttons[15] || x > STICK_THRESHOLD
              ? "right"
              : null;
    if (direction !== held) {
      held = direction;
      repeatAt = timestamp + REPEAT_DELAY;
      if (direction) moveFocus(direction);
    } else if (direction && timestamp >= repeatAt) {
      repeatAt = timestamp + REPEAT_INTERVAL;
      moveFocus(direction);
    }
    const fresh = (index: number) => buttons[index] && !pressed[index];
    if (fresh(0) && document.activeElement instanceof HTMLElement) {
      activate(document.activeElement);
      recoverFocus();
    }
    if (fresh(1)) {
      const origin = app.current?.Id;
      dismiss();
      recoverFocus(origin);
    }
    if (fresh(4)) step(-1);
    if (fresh(5)) step(1);
    if (fresh(6)) stepWithin(-1);
    if (fresh(7)) stepWithin(1);
    const modal = document.querySelector("dialog[open], [data-menu]");
    const game = modal ? undefined : gameInFocus();
    if (fresh(3) && game) app.toggleFavorite(game);
    if (fresh(9) && game) app.requestLaunch(game);
    pressed = buttons;
  }
  function start() {
    if (!frame) frame = requestAnimationFrame(poll);
  }
  function connected() {
    start();
    if (app.controller) return;
    if (app.preferences.ControllerOnConnect) app.controller = true;
    else
      app.toast({
        tone: "info",
        text: app.t("Mando conectado", "Controller connected"),
        action: {
          label: app.t("Modo mando", "Controller mode"),
          run: () => (app.controller = true),
        },
      });
  }
  window.addEventListener("gamepadconnected", connected);
  if (Array.from(navigator.getGamepads()).some((pad) => pad?.connected))
    start();
  return () => {
    window.removeEventListener("gamepadconnected", connected);
    cancelAnimationFrame(frame);
  };
}
