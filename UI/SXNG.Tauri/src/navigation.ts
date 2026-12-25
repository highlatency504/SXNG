import type { IconName } from "./icons";
import type { GameTab, Section, SettingsSection } from "./types";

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

export const settingsSections: {
  id: SettingsSection;
  icon: IconName;
  es: string;
  en: string;
}[] = [
  { id: "general", icon: "sliders", es: "General", en: "General" },
  { id: "appearance", icon: "palette", es: "Apariencia", en: "Appearance" },
  { id: "library", icon: "library", es: "Biblioteca", en: "Library" },
  { id: "storage", icon: "disk", es: "Almacenamiento", en: "Storage" },
  { id: "controls", icon: "gamepad", es: "Controles", en: "Controls" },
  { id: "engine", icon: "engine", es: "Motor", en: "Engine" },
  { id: "shortcuts", icon: "keyboard", es: "Atajos", en: "Shortcuts" },
  { id: "about", icon: "info", es: "Acerca de", en: "About" },
];

export const gameTabs: { id: GameTab; es: string; en: string }[] = [
  { id: "overview", es: "Resumen", en: "Overview" },
  { id: "profile", es: "Configuración", en: "Configuration" },
  { id: "executable", es: "Ejecutable", en: "Executable" },
];
