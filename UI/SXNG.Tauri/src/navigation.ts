import type { IconName } from "./icons";
import type { Section } from "./types";

export const navigation: {
  page: Section;
  icon: IconName;
  es: string;
  en: string;
}[] = [
  { page: "home", icon: "home", es: "Inicio", en: "Home" },
  { page: "library", icon: "library", es: "Biblioteca", en: "Library" },
  { page: "activity", icon: "activity", es: "Actividad", en: "Activity" },
  { page: "system", icon: "system", es: "Sistema", en: "System" },
  { page: "settings", icon: "settings", es: "Ajustes", en: "Settings" },
];
