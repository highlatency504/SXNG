export const normalize = (value: string) =>
  value
    .normalize("NFD")
    .replace(/\p{Diacritic}/gu, "")
    .toLocaleLowerCase();

export function matcher(query: string) {
  const words = normalize(query).split(/\s+/).filter(Boolean);
  return Object.assign(
    (text: string) => {
      const value = normalize(text);
      return words.every((word) => value.includes(word));
    },
    { empty: !words.length },
  );
}
