import type { Session } from "./types";

const DEADLINE = "guest process exceeded its execution deadline";
const NTSTATUS_ERROR = 0xc0000000;
const REASONS: Record<string, [es: string, en: string]> = {
  arguments: [
    "El motor no reconoce las opciones del launcher. Comprueba que ambos sean de la misma versión.",
    "The engine does not recognize the launcher options. Check that both come from the same version.",
  ],
  backup: [
    "No se pudo copiar las partidas, así que el juego no se inició. Puedes desactivar la copia en Ajustes, Almacenamiento.",
    "The saves could not be copied, so the game did not start. You can turn the copy off in Settings, Storage.",
  ],
  busy: [
    "Este título ya tiene una sesión abierta. Ciérrala antes de volver a iniciarlo.",
    "This title already has an open session. Close it before starting again.",
  ],
  guest: [
    "El juego se cerró antes de terminar de arrancar.",
    "The game closed before it finished starting.",
  ],
  handshake: [
    "El ejecutable no es compatible con esta versión del motor.",
    "The executable is not compatible with this engine version.",
  ],
  image: [
    "El motor no admite este ejecutable o el archivo está dañado.",
    "The engine does not support this executable, or the file is damaged.",
  ],
  input: [
    "El perfil de controles no se pudo aplicar.",
    "The control profile could not be applied.",
  ],
  link: [
    "El juego necesita funciones que el motor aún no tiene.",
    "The game needs features that the engine does not have yet.",
  ],
  load: [
    "Windows no pudo cargar el juego. Puede faltar un componente: revisa la pestaña Ejecutable.",
    "Windows could not load the game. A component may be missing: check the Executable tab.",
  ],
  process: [
    "Windows no pudo iniciar o supervisar el juego.",
    "Windows could not start or supervise the game.",
  ],
  read: [
    "No se pudo leer el ejecutable. Comprueba que la unidad siga conectada.",
    "The executable could not be read. Check that the drive is still connected.",
  ],
  settings: [
    "El archivo settings.json de este título no es válido.",
    "The settings.json file of this title is not valid.",
  ],
  state: [
    "No se pudo preparar la carpeta de datos del título.",
    "The data folder of the title could not be prepared.",
  ],
};
const ALIASES: Record<string, string> = {
  exports: "image",
  headers: "image",
  imports: "image",
  modules: "load",
  open: "read",
  protocol: "guest",
  sections: "image",
  tls: "image",
};

export interface Failure {
  deadline: boolean;
  reason?: [es: string, en: string];
  message: string;
}

function reasonOf(phase: string) {
  return REASONS[ALIASES[phase] ?? phase];
}

function report(detail: string): { phase?: string; message?: string } {
  const text = /\{.*\}\s*$/s.exec(detail);
  if (!text) return {};
  try {
    const value: unknown = JSON.parse(text[0]);
    if (!value || typeof value !== "object") return {};
    const { phase, message } = value as Record<string, unknown>;
    return {
      phase: typeof phase === "string" ? phase : undefined,
      message: typeof message === "string" ? message : undefined,
    };
  } catch {
    return {};
  }
}

export function reportedReason(detail: string) {
  return reasonOf(report(detail).phase ?? "");
}

export function exitCode(code: number) {
  return code >= NTSTATUS_ERROR
    ? `0x${code.toString(16).toUpperCase()}`
    : String(code);
}

export function failure(session: Session): Failure | null {
  if (session.phase !== "failed") return null;
  if (!session.detail) {
    if (session.guestExitCode === null) return null;
    const code = exitCode(session.guestExitCode);
    return {
      deadline: false,
      reason: [
        `El juego terminó con el código ${code}.`,
        `The game ended with code ${code}.`,
      ],
      message: "",
    };
  }
  const { phase = "", message = session.detail } = report(session.detail);
  return {
    deadline: message === DEADLINE,
    reason: reasonOf(phase),
    message: message.charAt(0).toUpperCase() + message.slice(1),
  };
}
