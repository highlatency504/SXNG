using System.ComponentModel;
using System.Globalization;

namespace SXNG.Launcher.Services;

public sealed partial class UiStrings : INotifyPropertyChanged
{
    internal static bool IsEnglish => App.Preferences.Language == "en";
    internal static CultureInfo Culture => CultureInfo.GetCultureInfo(IsEnglish ? "en-US" : "es-ES");

    public event PropertyChangedEventHandler? PropertyChanged;

    internal void Refresh() => PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(string.Empty));

    internal static string Text(string spanish, string english) => IsEnglish ? english : spanish;

    public string Home => Text("Inicio", "Home");
    public string Library => Text("Biblioteca", "Library");
    public string Compatibility => Text("Compatibilidad", "Compatibility");
    public string Sessions => Text("Sesiones", "Sessions");
    public string Settings => Text("Ajustes", "Settings");
    public string ControllerMode => Text("Modo mando", "Controller mode");
    public string CoreOffline => Text("Núcleo sin conectar", "Core disconnected");
    public string CoreTooltip => Text("El launcher todavía no está conectado a un núcleo de emulación", "The launcher is not connected to an emulation core yet");
    public string LastGame => Text("Última partida", "Last played");
    public string ResumeLastGame => Text("Continuar última partida", "Resume last game");
    public string Resume => Text("Continuar", "Resume");
    public string Favorites => Text("Favoritos", "Favorites");
    public string RecentGames => Text("Jugados recientemente", "Recently played");
    public string OpenLibrary => Text("Abrir biblioteca", "Open library");
    public string WeeklyActivity => Text("Actividad de los últimos 7 días", "Activity over the last 7 days");
    public string ViewSessions => Text("Ver sesiones", "View sessions");
    public string AddGame => Text("Añadir juego", "Add game");
    public string ImportFolder => Text("Buscar en una carpeta", "Scan a folder");
    public string ImportExecutable => Text("Seleccionar ejecutable", "Select an executable");
    public string EmptyLibrary => Text("Tu biblioteca está vacía", "Your library is empty");
    public string NoSessions => Text("Todavía no hay sesiones", "No sessions yet");
    public string All => Text("Todos", "All");
    public string PlayableGames => Text("Jugables", "Playable");
    public string SearchGames => Text("Buscar juegos", "Search games");
    public string NoMatches => Text("No hay juegos que coincidan", "No matching games");
    public string ClearSearch => Text("Restablecer búsqueda", "Reset search");
    public string Details => Text("Detalles", "Details");
    public string InspectExecutable => Text("Inspeccionar ejecutable", "Inspect executable");
    public string Launch => Text("Iniciar juego", "Launch game");
    public string Favorite => Text("Favorito", "Favorite");
    public string MyGames => Text("Mis juegos", "My games");
    public string Play => Text("Jugar", "Play");
    public string GameSettings => Text("Ajustes del juego", "Game settings");
    public string PreviousGame => Text("Juego anterior", "Previous game");
    public string NextGame => Text("Juego siguiente", "Next game");
    public string Browse => Text("Explorar", "Browse");
    public string ExitControllerMode => Text("Salir del modo mando", "Exit controller mode");
    public string Exit => Text("Salir", "Exit");
    public string Issues => Text("Con incidencias", "Has issues");
    public string Game => Text("Juego", "Game");
    public string Status => Text("Estado", "Status");
    public string LastTest => Text("Última prueba", "Last tested");
    public string CompatibilityNotes => Text("Notas de compatibilidad", "Compatibility notes");
    public string PlayTime => Text("Tiempo de juego", "Play time");
    public string LastSevenDays => Text("Últimos 7 días", "Last 7 days");
    public string SessionHistory => Text("Historial de sesiones", "Session history");
    public string BackToGame => Text("Volver al juego", "Back to game");
    public string Language => Text("Idioma", "Language");
    public string InterfaceLanguage => Text("Idioma de la interfaz", "Interface language");
    public string LanguageDescription => Text("Se aplica al instante a la navegación y a las pantallas del launcher.", "Applies immediately to the launcher navigation and screens.");
    public string Appearance => Text("Apariencia", "Appearance");
    public string Material => Text("Estilo de la interfaz", "Interface style");
    public string MaterialDescription => Text("Elige cuánto se ve el fondo de la carátula a través del launcher.", "Choose how much cover art shows through the launcher.");
    public string SmokedGlass => Text("Vidrio ahumado", "Smoked glass");
    public string SolidGraphite => Text("Grafito sólido", "Solid graphite");
    public string Animations => Text("Animaciones", "Animations");
    public string AnimationsDescription => Text("Suaviza los cambios de sección y de carátula.", "Smooths transitions between pages and covers.");
    public string Application => Text("Aplicación", "Application");
    public string StartupPage => Text("Pantalla de inicio", "Startup page");
    public string StartupDescription => Text("Elige la sección que se muestra al abrir S·X.", "Choose the section shown when S·X opens.");
    public string StartMaximized => Text("Iniciar en ventana maximizada", "Start maximized");
    public string MaximizedDescription => Text("Se aplica la próxima vez que abras el launcher.", "Applies the next time you open the launcher.");
    public string On => Text("Activadas", "On");
    public string Off => Text("Desactivadas", "Off");
    public string Yes => Text("Sí", "On");
    public string No => Text("No", "Off");
    public string SaveErrorTitle => Text("No se guardaron los ajustes", "Settings could not be saved");
    public string SaveErrorMessage => Text("Comprueba que S·X pueda escribir en su carpeta de datos y vuelve a intentarlo.", "Check that S·X can write to its data folder and try again.");
}
