# Verificación y laboratorio local

## Qué vive fuera de `main`

Desde la raíz de SXNG, resuelve el laboratorio con `SXNG_LAB_ROOT` o la carpeta hermana `../SXNG-Lab`. Desde un worktree, configura `SXNG_LAB_ROOT` para usar el laboratorio previsto. La rama `lab` versiona los fuentes y recetas mínimos por caso. El directorio local `runs/` queda ignorado. Cada prueba usa directorios propios para invitado generado, caché, datos y logs.

Para compartir una prueba con otro entorno, indica la revisión del kit en `lab` y la receta. Los datos privados permanecen en la máquina o en un canal acordado. Indica si solo se pudo verificar el build. Los builds de producto y los archivos versionados se revisan de manera independiente del kit.

## Comprobaciones de producto

Desde la raíz del repo en Windows, ejecuta el build de WinUI con .NET 10. Cuando exista `Engine/Cargo.toml`, verifica formato, build y lint del motor con el toolchain fijado por el proyecto. Un build local puede usar un directorio de compilación temporal fuera del checkout. Binarios y archivos intermedios quedan ignorados si una herramienta los genera junto al código.

```powershell
dotnet build UI/SXNG.Launcher/SXNG.Launcher.csproj -p:Platform=x64

Push-Location Engine
try {
    cargo fmt --all -- --check
    cargo build --locked --target x86_64-pc-windows-msvc
    cargo clippy --locked --target x86_64-pc-windows-msvc -- -D warnings
} finally {
    Pop-Location
}
```

Ejecuta cada comando por separado o comprueba su código de salida si automatizas el bloque. Lee `.gitignore` y revisa `git diff --check`, `git diff --cached --name-status` y `git ls-files` antes de cerrar. La revisión del índice debe incluir paths nuevos, extensiones de binarios, perfiles, archivos privados y cualquier directorio de laboratorio.

## Matriz de aceptación de B01

El kit del invitado y sus variantes se construyen localmente para cada ejecución. La receta del kit debe fijar fuentes, compilador, versión, destino, opciones del enlazador y la lista de símbolos esperados. Para probar funciones puras usa las interfaces de producto o un ejecutable del laboratorio que dependa de `Engine/` por ruta. Evita ampliar una API de producción solo para exponer detalles al kit.

| Caso | Entrada y ejecución | Resultado observable |
| --- | --- | --- |
| **L01 · Inspección válida** | `inspect` sobre el PE32+ x64 propio. Compara los encabezados e imports con los generados por el kit. | Arquitectura, entrada, secciones, lista de imports y presencia de TLS coinciden. El hash del archivo original se conserva. |
| **L02 · Formato inválido** | Una copia truncada y una imagen de arquitectura distinta. | Salida no cero con fase y motivo. El runner no mapea ni invoca el invitado. |
| **L03 · Servicio real** | `run` sobre `guest.exe`, con una operación que solo puede completar el servicio de SXNG. | La entrada se ejecuta en el PID del runner, el servicio recibe la solicitud y devuelve un valor que el invitado comprueba. Los eventos registran las tres etapas. |
| **L04 · Entrada y orden** | Arranque en frío de un invitado con TLS y marcador de entrada. | El orden de inicialización observado coincide con el contrato documentado. Se devuelve el código esperado y el invitado original queda intacto. |
| **L05 · Importación ausente** | Variante idéntica en la que falta un símbolo obligatorio de la lista admitida. | Error de enlace con módulo y símbolo, código no cero y ausencia del marcador de entrada. |
| **L06 · TLS y ciclo de hilo** | El hilo principal y otro creado mediante el servicio leen y modifican valores TLS distinguibles. Se espera al hilo con el mecanismo del kit. | Cada hilo conserva su valor, termina una vez y el proceso sale dentro del tiempo previsto. |
| **L07 · Archivos** | Crear, escribir y leer bytes conocidos en el estado del run. Solicitar después una ruta inválida según la política documentada. | Bytes idénticos y error esperado de la segunda operación. El kit comprueba que no hay cambios fuera de la raíz prevista. |
| **L08 · Fallo y reintento** | Forzar un error de E/S usando una ruta temporal preparada por el kit. Arrancar de nuevo con un destino válido. | Primer proceso devuelve error, cierra sus handles y termina. El segundo completa el caso de archivo. |
| **L09 · Independencia de sesiones** | Ejecutar dos veces el mismo invitado en procesos nuevos y con raíces diferentes. Usar marcadores de datos distintos. | Cada proceso completa el contrato. Datos y eventos quedan asociados a su propia raíz. El kit recoge los códigos de salida y confirma que ambos procesos terminaron. |

Asigna un límite de espera explícito a los ensayos de hilos y relanzamiento. Si vence, el kit debe reportar la última fase y cerrar solo el proceso de prueba que inició. Ejecuta los casos tanto por separado como en una secuencia completa. La evidencia de un caso incluye estado **pass**, **fail**, **blocked** o **not run**, comando, versión del kit o receta, y salida relevante. La documentación versionada guarda conclusiones y condiciones de reproducción. Retira los archivos temporales al finalizar.

## Experimento de caché existente

El experimento previo a B01 vive en `SXNG-Lab/experiments/cache_concurrency.py`. Usa Python 3 y el almacenamiento temporal del host. El resultado histórico fue ocho conversiones frente a una, con cuatro casos de prueba satisfactorios.

```powershell
$lab = $env:SXNG_LAB_ROOT
if ([string]::IsNullOrWhiteSpace($lab)) {
    $lab = Join-Path (Split-Path (Get-Location).Path -Parent) 'SXNG-Lab'
}
python -B (Join-Path $lab 'experiments/cache_concurrency.py')
```

Las sondas Rust de la [auditoría de VODKA](AUDITORIA-VODKA.md) están en `SXNG-Lab/kits/vodka-audit`. Su receta usa un checkout descartable de la revisión auditada y guarda únicamente los fuentes de las sondas en el laboratorio.

## Relevo para revisión

Incluye identificador de bloque y rama, commit base y commit a revisar, resumen del cambio y decisiones relevantes. Adjunta los IDs ejecutados, comandos exactos, resultado y limitaciones. Para cambios de rendimiento incluye la alternativa de control, entorno, configuración, tamaño de muestra y estado de caché. Los datos del invitado, logs completos y capturas se consultan desde el laboratorio solo cuando son necesarios para una revisión.
