import { reportedReason } from "./failure";

const SPANISH: Record<string, string> = {
  "A data folder is a link or a file.":
    "Una carpeta de datos es un enlace o un archivo. SXNG no la modifica.",
  "A controller setting is outside its supported range.":
    "Un ajuste del mando está fuera de su rango.",
  "A preset name needs # to # characters.":
    "El nombre del perfil debe tener entre # y # caracteres.",
  "A preset reference is invalid.":
    "La asignación de un perfil no es válida.",
  "A session is already running.": "Ya hay una sesión en marcha.",
  "A session is running.": "Hay una sesión en marcha.",
  "Another preset uses that name.": "Ya hay un perfil con ese nombre.",
  "At most # library folders are supported.":
    "La biblioteca admite # carpetas como máximo.",
  "At most # presets are supported.": "Se admiten # perfiles como máximo.",
  "Explicit confirmation is required to run trusted local software.":
    "Confirma el inicio antes de ejecutar este título.",
  "Invalid game library entry.": "La biblioteca contiene un título no válido.",
  "Invalid installation identity.":
    "El identificador de un título no es válido.",
  "Invalid preset identity.": "El identificador de un perfil no es válido.",
  "No local application data directory is available.":
    "Windows no indica dónde guardar los datos de la aplicación.",
  "Session timeout must be # or between # and # milliseconds.":
    "El límite de sesión debe ser # o estar entre # y # milisegundos.",
  "The base preset cannot be removed.":
    "El perfil predeterminado no se puede eliminar.",
  "The base preset keeps its name.":
    "El perfil predeterminado conserva su nombre.",
  "The copy no longer exists.": "La copia ya no existe.",
  "The destination folder does not exist.": "La carpeta de destino no existe.",
  "The destination name is invalid.": "El nombre del archivo no es válido.",
  "The file is not a compatible preset.":
    "El archivo no es un perfil compatible.",
  "The folder does not exist.": "La carpeta no existe.",
  "The folder has not been created yet.": "La carpeta aún no se ha creado.",
  "The installation has a running session.":
    "El título tiene una sesión en marcha.",
  "The installation is no longer in the library.":
    "El título ya no está en la biblioteca.",
  "The launcher data is busy.":
    "Otra ventana de SXNG está usando los datos. Vuelve a intentarlo.",
  "The launcher is closing.": "SXNG se está cerrando.",
  "The preset file is too large.": "El archivo del perfil es demasiado grande.",
  "The preset no longer exists.": "El perfil ya no existe.",
  "The runner is unavailable.": "El motor no está disponible.",
  "The runner operation timed out.": "El motor tardó demasiado en responder.",
  "The saves contain a link.":
    "Las partidas contienen un enlace a otra carpeta y no se pueden copiar.",
  "The session is no longer active.": "La sesión ya ha terminado.",
  "There are no saves to copy.": "Todavía no hay partidas que copiar.",
  "Unsupported activity schema.":
    "El registro de actividad es de otra versión de SXNG.",
  "Unsupported game library format.":
    "La biblioteca es de otra versión de SXNG.",
  "Unsupported library folder schema.":
    "La lista de carpetas es de otra versión de SXNG.",
  "Unsupported preset schema.": "Los perfiles son de otra versión de SXNG.",
  "Unsupported removed installation schema.":
    "La lista de títulos quitados es de otra versión de SXNG.",
  "Unsupported title profile schema.":
    "La configuración de los títulos es de otra versión de SXNG.",
};

export function describe(reason: unknown, language: "es" | "en") {
  const message = reason instanceof Error ? reason.message : String(reason);
  const reported = reportedReason(message);
  if (reported) return reported[language === "es" ? 0 : 1];
  if (language !== "es") return message;
  const amounts = message.match(/\d+/g) ?? [];
  return (
    SPANISH[message.replace(/\d+/g, "#")]?.replace(
      /#/g,
      () => amounts.shift() ?? "",
    ) ?? message
  );
}
