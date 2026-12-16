# Instrucciones de trabajo para SXNG

## Punto de partida

- Lee el [roadmap](docs/ROADMAP.md), la [arquitectura](docs/ARQUITECTURA.md) y el [manual de verificación](docs/VERIFICACION.md) antes de empezar un bloque. Abre la auditoría de VODKA cuando trabajes en un subsistema de referencia.
- Claude implementa el bloque solicitado y prepara el relevo. Codex diseña y revisa cuando lo pide el usuario. El usuario prioriza bloques, decide cambios de alcance y autoriza publicación. Mantén un solo responsable por zona de código a la vez.
- Trabaja sobre el estado real de Git. Registra la rama, el commit de partida y cualquier cambio ajeno antes de editar. Conserva los cambios y la autoría existentes.

## Límites de archivos

- `Engine/` contiene el motor y sus contratos de producción. `UI/` contiene WinUI y sus recursos. `docs/` contiene arquitectura, decisiones, operación y recetas reproducibles. Raíz para instrucciones y configuración del repositorio.
- Usa `SXNG_LAB_ROOT` si está definido. Por defecto, el laboratorio es `../SXNG-Lab` respecto de la raíz del repo. Versiona los fuentes mínimos de tests, fixtures sintéticos, kits y generadores en `lab`. Los ejecutables invitados, datos de títulos, capturas y resultados quedan fuera de Git. Un clon de `main` debe poder compilar el producto sin el laboratorio.
- Conserva en el laboratorio los fuentes y recetas mínimos para repetir una verificación. Usa una carpeta de ejecución por intento y retírala al terminar, después de anotar el resultado. Verifica la ruta absoluta y que la carpeta pertenece a esa ejecución antes de una limpieza recursiva. Las capturas, binarios, cachés, copias archivadas y respaldos de versiones requieren una petición expresa para conservarse. Las partidas y los datos del usuario quedan fuera de esa limpieza.
- `.gitignore` es un respaldo. Revisa los archivos staged antes del commit. Los casos de prueba nuevos, incluidos unitarios, viven en `lab`. Evita `git add -f`, módulos `#[cfg(test)]` para casos de prueba dentro del producto y rutas absolutas locales en documentos versionados.

## Diseño y código

- Usa el sentido de dependencias de la [arquitectura](docs/ARQUITECTURA.md). WinUI controla sesiones. El runner es dueño del ciclo de vida. El cargador PE desconoce el título, la UI y la GPU. Los servicios reciben contexto explícito y los perfiles reúnen la lógica específica de cada compilación.
- Escribe nombres claros, contratos acotados, errores que identifiquen la fase, y limpieza simétrica cuando una operación se interrumpe. Usa formatos versionados solo para contratos persistentes o entre procesos. Introduce una abstracción cuando la necesite un caso comprobable.
- Mantén `unsafe` cerca de Win32, FFI y carga de imágenes. Documenta sus invariantes, propiedad, alineación, concurrencia y ciclo de vida en `docs/`, con referencia al símbolo. Aplica la misma disciplina a límites de entrada y persistencia. El código nuevo usa nombres y tipos para expresar lo que hace. Reserva la explicación para la documentación. Conserva avisos legales y directivas que exige una herramienta. Evita una limpieza masiva de código previo por estilo.
- Usa Rust 2024 en el motor y las convenciones del proyecto C# para WinUI. Fija toolchain y dependencias del ejecutable cuando se creen. Rust usa `cargo fmt --check`, compilación con lockfile y Clippy en la parte que cambia. C# usa nulabilidad, asincronía para E/S y acceso a UI en su dispatcher. Mantén la UI, sus preferencias y el estado del motor como responsabilidades separadas.
- Registra una decisión breve si cambia un límite arquitectónico, el modelo de ejecución, un contrato de datos o la política de compatibilidad. Incluye contexto, opciones reales, decisión, consecuencias y validación. Actualiza el documento vigente y referencia decisiones sustituidas. [C4](https://c4model.com/) · [Architecture Decision Records](https://cognitect.com/blog/2011/11/15/documenting-architecture-decisions)
- Usa VODKA y otros proyectos como referencia medible. Si se propone incorporar código, declara la procedencia exacta y las obligaciones de la licencia antes de importarlo. El primer bloque usa un invitado propio y código de SXNG.

## Flujo diario

1. **Preparar.** Reclama una tarea disponible con `/claim` en [el roadmap de GitHub](https://github.com/highlatency504/SXNG/issues?q=is%3Aissue+is%3Aopen+label%3Aroadmap+label%3A%22type%3A+task%22+label%3A%22status%3A+ready%22). Escribe en el relevo el resultado, los límites y los criterios. Usa `work/<bloque>-<tema>` desde `main` para ramas de tareas y mantén una sola tarea de producto por diff.
2. **Implementar.** Haz primero el mínimo camino completo para la aceptación. Corrige incidencias reproducibles dentro del alcance. Cuando un cambio afecte dependencias entre componentes, persistencia o contratos públicos, documenta la decisión y ofrece un diff que pueda revisarse por separado.
3. **Verificar.** Ejecuta compilación y formato, y las recetas aplicables en el laboratorio. Registra comando, casos, versión de herramientas, resultado y cualquier prueba pendiente. `cargo test` sin casos ejecutados no valida el cambio. Si falla una dependencia del entorno, conserva el mensaje diagnóstico y avanza con verificaciones independientes.
4. **Entregar.** Abre un PR a `main` con una sola tarea del roadmap enlazada. Usa `Closes #n` para el PR final y `Refs #n` para una entrega parcial. Informa rama y commit, decisión, resultados, pendientes, y la revisión de `lab` si se usó. Corrige los hallazgos con el caso de regresión correspondiente. Los estados de trabajo se registran en las issues.

El flujo adapta de EGM la preparación, verificación y revisión con contexto fresco cuando el usuario la solicita. Las tareas pequeñas usan el relevo y el manual. Para un cambio que cruza límites, añade una decisión y un diff revisable. Los comandos del plugin y la disponibilidad de un segundo agente son herramientas opcionales. Continúa por el camino documentado si faltan.

## Git

- Identidad de este repositorio `HighLatency504 <highlatency@504.re>` para autor y committer de commits nuevos. Configúrala localmente. Antes de entregar, verifica `git log -1 --format="%an <%ae> | %cn <%ce>"`. Conserva la autoría de commits existentes.
- `main` y `lab` usan objetos SHA-256. Usa una versión de Git que admita ese formato y verifica `git rev-parse --show-object-format` en cada checkout. Para operaciones públicas con GitHub CLI usa [owner-gh.ps1](.github/scripts/owner-gh.ps1), que autentica `highlatency504` con Git Credential Manager para el comando solicitado.
- Usa commits pequeños que describan la intención. Haz `git diff --check`, revisa `git diff --cached --name-status` y confirma que la compilación y la evidencia corresponden al mismo contenido. El remoto previsto es `https://github.com/highlatency504/SXNG.git` y la rama principal es `main`.
- Publica ramas de producto y PRs según el alcance autorizado. `lab` tiene historia separada para los fuentes y recetas reproducibles de prueba. Los binarios, datos de títulos, capturas y resultados quedan en el laboratorio local. Una reescritura de historia, un cambio de licencia o una operación destructiva requieren autorización específica.
