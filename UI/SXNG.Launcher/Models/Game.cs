using Microsoft.UI.Xaml.Media;
using SXNG.Launcher.Services;
using SXNG.Library;
using Windows.UI;

namespace SXNG.Launcher.Models;

public enum CompatStatus
{
    Playable,
    Issues,
    MenusOnly,
    Untested,
}

public sealed class Game(GameInstallation installation)
{
    public GameInstallation Installation { get; } = installation;
    public string Id => Installation.Id.ToString("N");
    public string Title => Installation.Title;
    public CompatStatus Status { get; init; } = CompatStatus.Untested;
    public bool IsFavorite => Installation.IsFavorite;
    public string LocalizedSummary => UiStrings.Text("Compatibilidad por verificar", "Compatibility unverified");
    public string LocalizedNotes => UiStrings.Text("Todavía no hay resultados para esta instalación.",
        "There are no test results for this installation yet.");
    public DateTimeOffset? LastTested { get; init; }
    public Color Accent { get; } = Color.FromArgb(255, 60, 80, 90);

    public string StatusLabel => StatusPalette.Label(Status);
    public Brush StatusBrush => StatusPalette.Brush(Status);
    public Brush PosterBrush => CoverArt.Poster(this);
    public Brush BannerBrush => CoverArt.Banner(this);

    public string LastTestedLabel =>
        LastTested is { } d ? d.ToString("d MMM yyyy, HH:mm", UiStrings.Culture).Replace(".", "") : "—";
}

public sealed record PlaySession(Game Game, DateTimeOffset Start, int Minutes);

public enum Section
{
    Home,
    Library,
    Compatibility,
    Sessions,
    ControllerMode,
    Settings,
}
