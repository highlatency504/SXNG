import type { Preferences, SettingsSection } from "./types";

type Text = [es: string, en: string];
export type ControlsTab = "buttons" | "sticks" | "triggers" | "keyboard";

export interface SettingEntry {
  section: SettingsSection;
  label: Text;
  help?: Text;
  words?: string;
  key?: keyof Preferences;
  tab?: ControlsTab;
  lasting?: boolean;
}

const ENTRIES = {
  language: {
    section: "general",
    label: ["Idioma", "Language"],
    words: "español inglés spanish english",
    key: "Language",
    lasting: true,
  },
  startupPage: {
    section: "general",
    label: ["Empezar en", "Start on"],
    words: "inicio biblioteca home library página",
    key: "StartupPage",
  },
  startMaximized: {
    section: "general",
    label: ["Abrir maximizado", "Open maximized"],
    help: [
      "Se aplica la próxima vez que abras SXNG.",
      "Applies the next time you open SXNG.",
    ],
    words: "ventana window pantalla",
    key: "StartMaximized",
  },
  minimizeOnLaunch: {
    section: "general",
    label: ["Minimizar SXNG", "Minimize SXNG"],
    help: [
      "La ventana vuelve cuando termina la sesión.",
      "The window returns when the session ends.",
    ],
    words: "jugar play ventana window",
    key: "MinimizeOnLaunch",
  },
  trustedTitles: {
    section: "general",
    label: ["Títulos que se inician sin preguntar", "Titles that start directly"],
    words: "confianza confirmar trusted confirmation aviso",
  },
  resetAll: {
    section: "general",
    label: ["Restablecer los ajustes", "Reset the settings"],
    help: [
      "Vuelve a los valores iniciales. Conserva el idioma, los perfiles y las carpetas.",
      "Returns to the initial values. Keeps the language, profiles and folders.",
    ],
    words: "defecto default valores",
  },
  theme: {
    section: "appearance",
    label: ["Tema", "Theme"],
    words: "glass grafito graphite cristal transparencia desenfoque blur",
    key: "UseGlass",
  },
  accent: {
    section: "appearance",
    label: ["Color de acento", "Accent color"],
    help: [
      "Botones, selección y elementos activos.",
      "Buttons, selection and active elements.",
    ],
    words: "aguamarina azul violeta rosa naranja lima portada artwork",
    key: "Accent",
  },
  ambientArtwork: {
    section: "appearance",
    label: ["Ambiente con la portada", "Artwork ambience"],
    help: [
      "El último título tiñe el fondo de toda la aplicación.",
      "The latest title tints the whole application background.",
    ],
    words: "fondo background glass",
    key: "AmbientArtwork",
  },
  ambientIntensity: {
    section: "appearance",
    label: ["Intensidad del ambiente", "Ambience intensity"],
    words: "fondo background brillo brightness",
    key: "AmbientIntensity",
  },
  animations: {
    section: "appearance",
    label: ["Animaciones", "Animations"],
    help: [
      "Si Windows las tiene desactivadas, tampoco se muestran aquí.",
      "Windows settings that turn them off also apply here.",
    ],
    words: "movimiento motion transiciones",
    key: "Animations",
  },
  interfaceScale: {
    section: "appearance",
    label: ["Tamaño de la interfaz", "Interface size"],
    words: "escala texto letra zoom scale text font",
    key: "InterfaceScale",
  },
  folders: {
    section: "library",
    label: ["Carpetas de juegos", "Game folders"],
    words: "añadir add ruta path instalaciones buscar",
  },
  scanOnStart: {
    section: "library",
    label: ["Buscar al abrir SXNG", "Search when SXNG opens"],
    help: [
      "Revisa las carpetas en segundo plano. Lo que quitaste de la biblioteca no vuelve a aparecer.",
      "Checks the folders in the background. Titles you removed do not come back.",
    ],
    words: "escanear scan automático",
  },
  libraryView: {
    section: "library",
    label: ["Vista", "View"],
    words: "cuadrícula lista grid list",
    key: "LibraryView",
  },
  librarySort: {
    section: "library",
    label: ["Orden", "Order"],
    words: "ordenar nombre tiempo sort name time",
    key: "LibrarySort",
  },
  coverSize: {
    section: "library",
    label: ["Tamaño de las portadas", "Cover size"],
    words: "cuadrícula grid pequeñas medianas grandes small medium large",
    key: "CoverSize",
  },
  removedTitles: {
    section: "library",
    label: ["Títulos quitados", "Removed titles"],
    words: "recuperar devolver restore ocultos hidden",
  },
  storageUsage: {
    section: "storage",
    label: ["Espacio usado", "Space in use"],
    words: "disco disk tamaño size caché cache registros logs vaciar clear",
  },
  backups: {
    section: "storage",
    label: ["Copias de las partidas", "Save copies"],
    words: "backup restaurar restore guardar guardadas saves seguridad",
  },
  backupBeforeSession: {
    section: "storage",
    label: ["Copiar antes de jugar", "Copy before playing"],
    help: [
      "Guarda una copia de las partidas al iniciar un título si han cambiado. Conserva las 5 últimas.",
      "Copies the saves when a title starts if they changed. Keeps the latest 5.",
    ],
    words: "backup automática automatic partidas saves seguridad",
    key: "BackupBeforeSession",
  },
  dataFolder: {
    section: "storage",
    label: ["Carpeta de datos", "Data folder"],
    words: "ruta path abrir open",
  },
  history: {
    section: "storage",
    label: ["Historial de sesiones", "Session history"],
    help: [
      "El tiempo total de cada título se conserva.",
      "The total time of each title is kept.",
    ],
    words: "borrar clear actividad activity",
  },
  buttons: {
    section: "controls",
    label: ["Botones del mando", "Controller buttons"],
    words: "remapear asignar remap binding",
    tab: "buttons",
  },
  sticks: {
    section: "controls",
    label: ["Sticks", "Sticks"],
    words: "zona muerta curva invertir intercambiar dead zone curve invert swap",
    tab: "sticks",
  },
  triggers: {
    section: "controls",
    label: ["Gatillos y vibración", "Triggers and vibration"],
    words: "recorrido travel rumble motor",
    tab: "triggers",
  },
  keyboard: {
    section: "controls",
    label: ["Teclado y ratón", "Keyboard and mouse"],
    words: "teclas asignar sensibilidad keys sensitivity remap",
    tab: "keyboard",
  },
  buttonPrompts: {
    section: "controls",
    label: ["Iconos de los botones", "Button icons"],
    help: [
      "Automático se adapta al mando conectado.",
      "Automatic follows the connected controller.",
    ],
    words: "xbox playstation nintendo",
    key: "ButtonPrompts",
  },
  controllerOnConnect: {
    section: "controls",
    label: [
      "Entrar en modo mando al conectarlo",
      "Enter controller mode when connected",
    ],
    help: [
      "Pantalla completa, textos más grandes y ayuda de botones.",
      "Full screen, larger text and button hints.",
    ],
    words: "gamepad automático",
    key: "ControllerOnConnect",
  },
  sessionLimit: {
    section: "engine",
    label: ["Límite de sesión", "Session limit"],
    words: "tiempo segundos time seconds",
  },
  conversionCache: {
    section: "engine",
    label: ["Caché de conversiones", "Conversion cache"],
    words: "cache lectura escritura read write",
  },
  shortcuts: {
    section: "shortcuts",
    label: ["Atajos de teclado y mando", "Keyboard and controller shortcuts"],
    words: "teclas keys combinación",
  },
  about: {
    section: "about",
    label: ["Versión y licencias", "Version and licenses"],
    words: "github mit código code acerca",
  },
} satisfies Record<string, SettingEntry>;

export type SettingId = keyof typeof ENTRIES;
export const SETTINGS: Record<SettingId, SettingEntry> = ENTRIES;
export const settingIds = Object.keys(ENTRIES) as SettingId[];

export function sectionKeys(section?: SettingsSection) {
  return Object.values(SETTINGS)
    .filter(
      (entry) => !entry.lasting && (!section || entry.section === section),
    )
    .flatMap((entry) => entry.key ?? []);
}

export function searchable({ label, help, words }: SettingEntry) {
  return [...label, ...(help ?? []), words].join(" ");
}
