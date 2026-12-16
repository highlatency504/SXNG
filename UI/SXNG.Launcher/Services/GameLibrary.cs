using SXNG.Launcher.Models;
using Windows.UI;

namespace SXNG.Launcher.Services;

public sealed class GameLibrary
{
    public IReadOnlyList<Game> Games { get; init; } = [];

    /// <summary>Sesiones de juego, la más reciente primero.</summary>
    public IReadOnlyList<PlaySession> Sessions { get; init; } = [];

    public Game? LastPlayed => Sessions.FirstOrDefault()?.Game ?? Games.FirstOrDefault();
    public IEnumerable<Game> Favorites => Games.Where(g => g.IsFavorite);
    public IEnumerable<Game> RecentlyPlayed(int count) => Sessions.Select(s => s.Game).Distinct().Take(count);
    public Game? Find(string id) => Games.FirstOrDefault(g => g.Id == id);

    /// <summary>Datos de ejemplo hasta que exista el escáner de juegos y el registro de sesiones reales.</summary>
    public static GameLibrary CreateSample()
    {
        var now = DateTimeOffset.Now;
        DateTimeOffset Ago(int days, int hour, int minute) =>
            new DateTimeOffset(now.Date.AddDays(-days).AddHours(hour).AddMinutes(minute), now.Offset);

        var horizonte = new Game
        {
            Id = "horizonte-cero", Title = "Horizonte Cero", Status = CompatStatus.Playable,
            Summary = "Sin incidencias conocidas.",
            Notes = "Arranca, guarda y carga partidas correctamente. Rendimiento estable a 60 fps en las pruebas.",
            EnglishSummary = "No known issues.", EnglishNotes = "Starts, saves and loads games correctly. Stable at 60 fps in testing.",
            LastTested = Ago(1, 22, 41), Accent = Color.FromArgb(255, 0xC9, 0x6A, 0x3C),
        };
        var circuito = new Game
        {
            Id = "circuito-ambar", Title = "Circuito Ámbar", Status = CompatStatus.Issues, IsFavorite = true,
            Summary = "Parpadeos en algunas pistas.",
            Notes = "El juego inicia y es jugable. Se han detectado parpadeos intermitentes en determinadas pistas, sin afectar al progreso.",
            EnglishSummary = "Flickering on some tracks.", EnglishNotes = "The game starts and is playable. Some tracks flicker intermittently, with no effect on progress.",
            LastTested = Ago(2, 19, 18), Accent = Color.FromArgb(255, 0xD9, 0x4A, 0x3A),
        };
        var bosque = new Game
        {
            Id = "bosque-umbral", Title = "Bosque Umbral", Status = CompatStatus.Playable, IsFavorite = true,
            Summary = "Sin incidencias conocidas.",
            Notes = "Jugable de principio a fin. Pequeños tirones al cargar zonas nuevas.",
            EnglishSummary = "No known issues.", EnglishNotes = "Playable from start to finish, with minor stutter when new areas load.",
            LastTested = Ago(3, 17, 9), Accent = Color.FromArgb(255, 0x4E, 0x8A, 0x3F),
        };
        var marea = new Game
        {
            Id = "marea-negra", Title = "Marea Negra", Status = CompatStatus.MenusOnly,
            Summary = "Se queda en el menú principal.",
            Notes = "Llega al menú principal, pero la carga de partida se bloquea al compilar sombreadores.",
            EnglishSummary = "Stops at the main menu.", EnglishNotes = "The main menu opens, but gameplay stalls during shader compilation.",
            LastTested = Ago(5, 20, 2), Accent = Color.FromArgb(255, 0x2E, 0x5B, 0x6E),
        };
        var orbita = new Game
        {
            Id = "orbita-nula", Title = "Órbita Nula", Status = CompatStatus.Untested,
            Summary = "Pendiente de prueba.", Notes = "Todavía no se ha probado en esta versión del emulador.",
            EnglishSummary = "Awaiting testing.", EnglishNotes = "This version of the emulator has not been tested with this game yet.",
            LastTested = Ago(4, 21, 27), Accent = Color.FromArgb(255, 0x3D, 0x5C, 0x8C),
        };
        var valle = new Game
        {
            Id = "valle-ceniza", Title = "Valle de Ceniza", Status = CompatStatus.Issues,
            Summary = "Audio entrecortado en cinemáticas.",
            Notes = "Jugable. El audio se entrecorta durante las cinemáticas pregrabadas.",
            EnglishSummary = "Choppy audio during cutscenes.", EnglishNotes = "Playable. Audio stutters during prerecorded cutscenes.",
            LastTested = Ago(6, 18, 45), Accent = Color.FromArgb(255, 0xC0, 0x6B, 0x3A),
        };

        return new GameLibrary
        {
            Games = [horizonte, circuito, bosque, marea, orbita, valle],
            Sessions =
            [
                new(horizonte, Ago(0, 18, 5), 23),
                new(circuito, Ago(1, 21, 10), 83),
                new(bosque, Ago(2, 19, 30), 53),
                new(horizonte, Ago(3, 22, 0), 37),
                new(circuito, Ago(4, 20, 15), 60),
                new(bosque, Ago(5, 17, 40), 46),
                new(horizonte, Ago(6, 21, 20), 32),
            ],
        };
    }
}
