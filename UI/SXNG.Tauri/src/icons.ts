import arrowLeft from "@phosphor-icons/core/regular/arrow-left.svg?raw";
import arrowSquareOut from "@phosphor-icons/core/regular/arrow-square-out.svg?raw";
import arrowsClockwise from "@phosphor-icons/core/regular/arrows-clockwise.svg?raw";
import books from "@phosphor-icons/core/regular/books.svg?raw";
import caretRight from "@phosphor-icons/core/regular/caret-right.svg?raw";
import check from "@phosphor-icons/core/regular/check.svg?raw";
import code from "@phosphor-icons/core/regular/code.svg?raw";
import copy from "@phosphor-icons/core/regular/copy.svg?raw";
import copySimple from "@phosphor-icons/core/regular/copy-simple.svg?raw";
import cpu from "@phosphor-icons/core/regular/cpu.svg?raw";
import file from "@phosphor-icons/core/regular/file.svg?raw";
import floppyDisk from "@phosphor-icons/core/regular/floppy-disk.svg?raw";
import folderOpen from "@phosphor-icons/core/regular/folder-open.svg?raw";
import gameController from "@phosphor-icons/core/regular/game-controller.svg?raw";
import hardDrive from "@phosphor-icons/core/regular/hard-drive.svg?raw";
import house from "@phosphor-icons/core/regular/house.svg?raw";
import info from "@phosphor-icons/core/regular/info.svg?raw";
import magnifyingGlass from "@phosphor-icons/core/regular/magnifying-glass.svg?raw";
import memory from "@phosphor-icons/core/regular/memory.svg?raw";
import minus from "@phosphor-icons/core/regular/minus.svg?raw";
import monitor from "@phosphor-icons/core/regular/monitor.svg?raw";
import plus from "@phosphor-icons/core/regular/plus.svg?raw";
import pulse from "@phosphor-icons/core/regular/pulse.svg?raw";
import rows from "@phosphor-icons/core/regular/rows.svg?raw";
import slidersHorizontal from "@phosphor-icons/core/regular/sliders-horizontal.svg?raw";
import square from "@phosphor-icons/core/regular/square.svg?raw";
import squaresFour from "@phosphor-icons/core/regular/squares-four.svg?raw";
import star from "@phosphor-icons/core/regular/star.svg?raw";
import trash from "@phosphor-icons/core/regular/trash.svg?raw";
import warningCircle from "@phosphor-icons/core/regular/warning-circle.svg?raw";
import x from "@phosphor-icons/core/regular/x.svg?raw";
import booksDuotone from "@phosphor-icons/core/duotone/books-duotone.svg?raw";
import cpuDuotone from "@phosphor-icons/core/duotone/cpu-duotone.svg?raw";
import folderOpenDuotone from "@phosphor-icons/core/duotone/folder-open-duotone.svg?raw";
import gameControllerDuotone from "@phosphor-icons/core/duotone/game-controller-duotone.svg?raw";
import hardDriveDuotone from "@phosphor-icons/core/duotone/hard-drive-duotone.svg?raw";
import houseDuotone from "@phosphor-icons/core/duotone/house-duotone.svg?raw";
import infoDuotone from "@phosphor-icons/core/duotone/info-duotone.svg?raw";
import magnifyingGlassDuotone from "@phosphor-icons/core/duotone/magnifying-glass-duotone.svg?raw";
import memoryDuotone from "@phosphor-icons/core/duotone/memory-duotone.svg?raw";
import monitorDuotone from "@phosphor-icons/core/duotone/monitor-duotone.svg?raw";
import pulseDuotone from "@phosphor-icons/core/duotone/pulse-duotone.svg?raw";
import slidersHorizontalDuotone from "@phosphor-icons/core/duotone/sliders-horizontal-duotone.svg?raw";
import warningCircleDuotone from "@phosphor-icons/core/duotone/warning-circle-duotone.svg?raw";
import dotsThree from "@phosphor-icons/core/bold/dots-three-bold.svg?raw";
import playFill from "@phosphor-icons/core/fill/play-fill.svg?raw";
import starFill from "@phosphor-icons/core/fill/star-fill.svg?raw";
import stopFill from "@phosphor-icons/core/fill/stop-fill.svg?raw";
import counterClockwise from "@phosphor-icons/core/regular/arrow-counter-clockwise.svg?raw";
import bug from "@phosphor-icons/core/regular/bug.svg?raw";
import history from "@phosphor-icons/core/regular/clock-counter-clockwise.svg?raw";
import downloadSimple from "@phosphor-icons/core/regular/download-simple.svg?raw";
import engine from "@phosphor-icons/core/regular/engine.svg?raw";
import exportIcon from "@phosphor-icons/core/regular/export.svg?raw";
import graphicsCard from "@phosphor-icons/core/regular/graphics-card.svg?raw";
import keyboard from "@phosphor-icons/core/regular/keyboard.svg?raw";
import mouse from "@phosphor-icons/core/regular/mouse.svg?raw";
import palette from "@phosphor-icons/core/regular/palette.svg?raw";
import pencil from "@phosphor-icons/core/regular/pencil-simple.svg?raw";
import pin from "@phosphor-icons/core/regular/push-pin.svg?raw";
import sliders from "@phosphor-icons/core/regular/sliders.svg?raw";
import speaker from "@phosphor-icons/core/regular/speaker-high.svg?raw";
import vibrate from "@phosphor-icons/core/regular/vibrate.svg?raw";
import engineDuotone from "@phosphor-icons/core/duotone/engine-duotone.svg?raw";
import keyboardDuotone from "@phosphor-icons/core/duotone/keyboard-duotone.svg?raw";
import paletteDuotone from "@phosphor-icons/core/duotone/palette-duotone.svg?raw";
import slidersDuotone from "@phosphor-icons/core/duotone/sliders-duotone.svg?raw";
import mouseDuotone from "@phosphor-icons/core/duotone/mouse-duotone.svg?raw";
import vibrateDuotone from "@phosphor-icons/core/duotone/vibrate-duotone.svg?raw";

const content = (svg: string) => svg.replace(/^<svg[^>]*>|<\/svg>\s*$/g, "");

const regular = {
  home: content(house),
  library: content(books),
  activity: content(pulse),
  system: content(cpu),
  settings: content(slidersHorizontal),
  code: content(code),
  gamepad: content(gameController),
  plus: content(plus),
  search: content(magnifyingGlass),
  star: content(star),
  folder: content(folderOpen),
  save: content(floppyDisk),
  file: content(file),
  chevron: content(caretRight),
  back: content(arrowLeft),
  check: content(check),
  external: content(arrowSquareOut),
  close: content(x),
  warning: content(warningCircle),
  info: content(info),
  grid: content(squaresFour),
  list: content(rows),
  trash: content(trash),
  refresh: content(arrowsClockwise),
  copy: content(copy),
  memory: content(memory),
  disk: content(hardDrive),
  display: content(monitor),
  minimize: content(minus),
  maximize: content(square),
  restore: content(copySimple),
  more: content(dotsThree),
  play: content(playFill),
  stop: content(stopFill),
  undo: content(counterClockwise),
  import: content(downloadSimple),
  export: content(exportIcon),
  engine: content(engine),
  keyboard: content(keyboard),
  mouse: content(mouse),
  palette: content(palette),
  pencil: content(pencil),
  pin: content(pin),
  sliders: content(sliders),
  vibrate: content(vibrate),
  bug: content(bug),
  graphics: content(graphicsCard),
  history: content(history),
  speaker: content(speaker),
};

export type IconName = keyof typeof regular;
export type IconTone = "regular" | "duotone" | "fill";

const alternatives: Record<
  Exclude<IconTone, "regular">,
  Partial<Record<IconName, string>>
> = {
  duotone: {
    home: content(houseDuotone),
    library: content(booksDuotone),
    activity: content(pulseDuotone),
    system: content(cpuDuotone),
    settings: content(slidersHorizontalDuotone),
    gamepad: content(gameControllerDuotone),
    folder: content(folderOpenDuotone),
    warning: content(warningCircleDuotone),
    info: content(infoDuotone),
    memory: content(memoryDuotone),
    disk: content(hardDriveDuotone),
    display: content(monitorDuotone),
    search: content(magnifyingGlassDuotone),
    engine: content(engineDuotone),
    keyboard: content(keyboardDuotone),
    mouse: content(mouseDuotone),
    palette: content(paletteDuotone),
    sliders: content(slidersDuotone),
    vibrate: content(vibrateDuotone),
  },
  fill: { star: content(starFill) },
};

export function icon(name: IconName, tone: IconTone) {
  return (tone !== "regular" && alternatives[tone][name]) || regular[name];
}
