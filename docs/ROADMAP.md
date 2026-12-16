# Roadmap del motor SXNG

**Primer bloque para Claude: [B01](#b01-cargador-y-servicios-básicos).** El resultado es una ejecución reproducible de un invitado x64 propio desde `sxng-runner` en Windows, con evidencia de carga, TLS, hilos y archivos. Los casos de prueba se construyen y ejecutan en el laboratorio externo. Esta fase se completa antes de introducir Scarlett o la integración de WinUI.

La referencia de compatibilidad para Scarlett es la instalación de VODKA que ya funciona. Los módulos de VODKA orientan la paridad y el orden de las pruebas. SXNG conserva el menú F10 con diseño y perfiles propios, sobre el mismo sistema de opciones que usa WinUI. El [diseño del motor](ARQUITECTURA.md) y la [auditoría](AUDITORIA-VODKA.md) justifican los límites.

## Alcance y dependencias

Las [issues del roadmap](https://github.com/highlatency504/SXNG/issues?q=is%3Aissue+label%3Aroadmap) registran alcance, dependencias, asignaciones y resultado de cada tarea. Su [definición inicial](../.github/roadmap.json) permite crear y reconciliar las issues y etiquetas. B02 y B03 pueden avanzar en paralelo cuando B01 esté cerrado. Ante un bloqueo de plataforma, registra el motivo en la issue y continúa por las ramas de trabajo independientes.

## Reclamar y entregar una tarea

- Comenta `/claim` en la issue de una tarea con `status: ready`. El workflow comprueba dependencias y asignación vigente. `/unclaim` libera tu asignación cuando la tarea queda sin PR abierto propio.
- Trabaja desde `main` en una rama como `work/b01-1-inspeccion-pe`. Para cada PR usa una sola referencia en una línea, `Closes #n` al completar la tarea o `Refs #n` para un cambio parcial. GitHub cierra la issue al integrar el PR de cierre en `main`. El workflow actualiza estados, etiquetas y dependencias.
- Los PRs a `main` compilan WinUI y, cuando existe, el motor. CI también ejecuta las pruebas simuladas del roadmap desde `lab`. Pon la revisión del kit y los resultados de otras pruebas en el PR. Los workflows de metadatos ejecutan exclusivamente el script de la rama predeterminada. [Eventos y seguridad de GitHub Actions](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#pull_request_target)
- Un mantenedor puede ejecutar el workflow **Roadmap** con `seed` para crear las issues y etiquetas iniciales o recuperar una siembra incompleta, y con `reconcile` para actualizar relaciones y estados. La ejecución evita duplicar las issues identificadas y preserva los criterios añadidos manualmente.
- En Windows, usa `./.github/scripts/owner-gh.ps1` delante de los argumentos de GitHub CLI para reclamar tareas y abrir PRs con la cuenta del proyecto. El script comprueba la identidad antes de ejecutar el comando. Para `git push`, configura `credential.https://github.com.username` como `highlatency504` en tu checkout.

## B01 Cargador y servicios básicos

### B01.1 · Inspección y contrato del runner

- Crea el workspace Cargo bajo `Engine/` con un ejecutable `sxng-runner`. Fija una versión de Rust verificada para `x86_64-pc-windows-msvc` y versiona el lockfile. Empieza con módulos acotados, subdivide crates cuando lo necesite una frontera demostrada.
- Expón `inspect <image>` como operación de solo lectura y `run <image> --state-dir <dir>` como ejecución explícita. `inspect` devuelve arquitectura, entrada, secciones, módulos importados y presencia de TLS. Define en documentación códigos de salida estables y el formato de resultados que leerá el kit. Registra la fase y el motivo cuando falle.
- Reconoce el subconjunto PE32+ x64 que exige el invitado propio. Valida tamaños, arquitectura, rangos de secciones y referencias antes de cargar. Registra límites de ese subconjunto. Usa el caso `L01` para la imagen válida y `L02` para truncado y arquitectura incompatible.

### B01.2 · Primera ejecución controlada

- Usa el cargador de Windows donde cubra el contrato elegido. El kit compila un `guest.exe` PE32+ x64 propio, con entrada explícita y una lista pequeña de símbolos de servicio acordados. Un módulo DLL propio puede servir como prueba intermedia de enlace. Documenta el ABI, el subconjunto PE admitido y qué inicializa Windows. Para cerrar B01, el código de `guest.exe` debe ejecutar dentro del proceso `sxng-runner`, pedir un servicio real de SXNG y conservar intacto su archivo original.
- Define un registro de importaciones para el invitado de prueba. Distingue la API que provee SXNG, la delegación concreta al host y el símbolo sin soporte. Un símbolo obligatorio ausente falla de forma explícita antes de llamar a la entrada. Un análisis de imports y un callback llamado directamente desde una prueba son controles intermedios. El caso `L03` exige cruzar la frontera invitado–servicio.
- Construye el kit fuera de Git. La entrada escribe un marcador y devuelve un código acordado. Registra el orden de eventos con `L04`, y valida el error de resolución con `L05`.

### B01.3 · TLS, hilos, archivos y cierre

- Verifica TLS en el hilo de inicio y en un hilo creado durante la sesión. Usa valores distinguibles entre hilos y comprueba su independencia. Documenta qué inicializa Windows y qué registra SXNG. El invitado pide crear y esperar un hilo por la interfaz de servicios probada.
- Expón al invitado una raíz de trabajo de la sesión y cubre crear, escribir, leer y cerrar un archivo. Prueba que una ruta inválida devuelve el error acordado. Define la política de rutas soportadas y conserva handles hasta terminar cada operación.
- Cierra los recursos al finalizar con éxito y tras una inicialización incompleta. Repite la ejecución en un proceso nuevo con directorio de estado independiente y prueba un fallo de E/S recuperable. Captura los resultados de `L06` a `L09`. Documenta las operaciones pendientes en compatibilidad.

### Entrega de B01

- Diff del producto y documentación del contrato del runner. Los fuentes del invitado y sus generadores permanecen en el laboratorio.
- Revisión por pasos `B01.1` a `B01.3`. Cada commit debe compilar. El bloque se cierra con la ejecución completa y el reporte de aceptación.
- Quedan para otros bloques el PE comercial, los parches de juego, la traducción gráfica, el gestor de biblioteca, el menú F10 y cualquier despliegue en consola física.

### Encargo listo para Claude

> Implementa B01 de `docs/ROADMAP.md` en este checkout. Lee `AGENTS.md` y `docs/VERIFICACION.md`. Empieza por B01.1 y conserva el alcance de los tres cortes. Trabaja con un invitado PE x64 propio y su kit en `SXNG-Lab`. Demuestra la entrada, los servicios, TLS, hilos, E/S y el cierre con L01–L09. Entrega la rama o commit local, las decisiones que cambien el contrato, los comandos exactos, los resultados y cualquier pendiente. Deja disponible el diff para revisión de Codex.

## B05 · Preparación de la comparación Scarlett

Captura la identidad de la compilación que ya funciona, versión exacta de VODKA, hash de binarios admitidos, perfil Series y opciones efectivas. Registra host, GPU, controlador y runtimes. Repite dos veces la referencia sin cambios para medir variación. Compara el candidato en la misma escena, modo gráfico y estado de caché. Los fps generados se registran aparte de los renderizados. Comprueba imagen, audio y guardado antes de atribuir una mejora a rendimiento. Los resultados detallados y los datos del título permanecen en almacenamiento local.

Para escala vertical, mide tiempos de trabajo y de espera, presión de memoria y fallos de residencia antes de subir workers. Para escala horizontal, comprueba que un segundo perfil y una segunda sesión pueden usar el núcleo genérico con datos aislados. Conserva un mapa de capacidades con la ubicación de su implementación y un caso de aceptación. B07 considera cerrada una capacidad tras comprobar su comportamiento, sus errores y su coste bajo condiciones registradas.
