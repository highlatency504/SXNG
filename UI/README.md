# S·X NG — Launcher (UI)

Launcher de escritorio en **WinUI 3 + Windows App SDK 2.7 + .NET 10**, sin empaquetar (exe normal, el runtime va incluido).

## Compilar y ejecutar

```powershell
cd SXNG.Launcher
dotnet build -p:Platform=x64
.\bin\x64\Debug\net10.0-windows10.0.26100.0\SXNG.exe
```

## Estructura

| Carpeta | Contenido |
|---|---|
| `Themes/SxngTheme.xaml` | Colores, cristal, tipografía y estilos de botones, chips, pósteres y filas (con animaciones) |
| `MainWindow.*` | Ventana: barra de título propia, barra lateral, fondo con fundido, avisos, entrada de mando |
| `Pages/` | Inicio, Biblioteca, Compatibilidad, Sesiones y Modo mando |
| `Services/` | Datos de ejemplo (`GameLibrary`), carátulas (`CoverArt`), mando (`GamepadInput`), animación (`Motion`) |
| `Assets/Covers/` | Carátulas `{id}.poster.*` (vertical) y `{id}.banner.*` (horizontal). Ahora son recortes de las maquetas |

## Controles

| Acción | Mando | Teclado |
|---|---|---|
| Moverse | Cruceta / stick izquierdo | Flechas, Tab |
| Aceptar / jugar | A | Enter |
| Ajustes del juego | Y | Y (en Modo mando) |
| Atrás / salir de Modo mando | B | Esc |
| Sección anterior / siguiente | LB / RB | — |
| Entrar o salir de Modo mando | Vista | — |
| Pantalla completa | Menú | F11 |

Las pistas de botones del mando (A/Y/B) solo aparecen con un mando conectado.

## Pendiente

- Conectar el núcleo de emulación («Jugar» solo muestra un aviso).
- Escáner real de juegos, registro de sesiones y ajustes por juego (los datos actuales son de ejemplo).
- Carátulas definitivas en alta resolución.
