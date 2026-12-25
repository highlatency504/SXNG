import type { Accent } from "./types";

export const ACCENTS: Record<Exclude<Accent, "artwork">, string> = {
  aqua: "#22e3dd",
  blue: "#6db3ff",
  violet: "#b59cff",
  pink: "#ff8ec0",
  orange: "#ffac5c",
  lime: "#b5e550",
};

const SAMPLE = 32;
const BINS = 24;
const MIN_CHROMA = 0.045;
const MIN_WEIGHT = 0.6;

function hueAndChroma(red: number, green: number, blue: number) {
  const linear = (value: number) => {
    const level = value / 255;
    return level <= 0.04045 ? level / 12.92 : ((level + 0.055) / 1.055) ** 2.4;
  };
  const [r, g, b] = [linear(red), linear(green), linear(blue)];
  const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
  const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
  const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
  const first = 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s;
  const second = 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s;
  return {
    hue: (Math.atan2(second, first) * 180) / Math.PI,
    chroma: Math.hypot(first, second),
  };
}

export function dominantHue(pixels: Uint8ClampedArray) {
  const bins = Array.from({ length: BINS }, () => ({ weight: 0, x: 0, y: 0 }));
  for (let index = 0; index < pixels.length; index += 4) {
    if (pixels[index + 3] < 128) continue;
    const { hue, chroma } = hueAndChroma(
      pixels[index],
      pixels[index + 1],
      pixels[index + 2],
    );
    if (chroma < MIN_CHROMA) continue;
    const bin = bins[Math.floor((((hue + 360) % 360) / 360) * BINS) % BINS];
    const angle = (hue * Math.PI) / 180;
    bin.weight += chroma;
    bin.x += chroma * Math.cos(angle);
    bin.y += chroma * Math.sin(angle);
  }
  const groups = bins.map((bin, index) => {
    const near = [bins[(index + BINS - 1) % BINS], bin, bins[(index + 1) % BINS]];
    return {
      weight: near.reduce((total, item) => total + item.weight, 0),
      x: near.reduce((total, item) => total + item.x, 0),
      y: near.reduce((total, item) => total + item.y, 0),
    };
  });
  const best = groups.reduce((first, second) =>
    second.weight > first.weight ? second : first,
  );
  return best.weight < MIN_WEIGHT
    ? null
    : Math.round(((Math.atan2(best.y, best.x) * 180) / Math.PI + 360) % 360);
}

export async function artworkAccent(source: string) {
  const image = new Image();
  image.src = source;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = SAMPLE;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) return null;
  context.drawImage(image, 0, 0, SAMPLE, SAMPLE);
  const hue = dominantHue(context.getImageData(0, 0, SAMPLE, SAMPLE).data);
  return hue === null ? null : `oklch(0.82 0.13 ${hue})`;
}
