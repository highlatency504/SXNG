using Microsoft.UI.Xaml.Media;
using SXNG.Launcher.Services;
using Windows.UI;

namespace SXNG.Launcher.Models;

public enum CompatStatus
{
    Playable,
    Issues,
    MenusOnly,
    Untested,
}

public sealed class Game
{
    public string Id { get; init; } = "";
    public string Title { get; init; } = "";
    public CompatStatus Status { get; init; }
    public bool IsFavorite { get; set; }

    /// <summary>Resumen corto de la incidencia principal (ficha de compatibilidad).</summary>
    public string Summary { get; init; } = "";
    public string? EnglishSummary { get; init; }

    /// <summary>Notas largas de compatibilidad.</summary>
    public string Notes { get; init; } = "";
    public string? EnglishNotes { get; init; }
    public string LocalizedSummary => UiStrings.IsEnglish ? EnglishSummary ?? Summary : Summary;
    public string LocalizedNotes => UiStrings.IsEnglish ? EnglishNotes ?? Notes : Notes;

    public DateTimeOffset? LastTested { get; init; }

    /// <summary>Color de respaldo cuando no hay carátula.</summary>
    public Color Accent { get; init; } = Color.FromArgb(255, 60, 80, 90);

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
