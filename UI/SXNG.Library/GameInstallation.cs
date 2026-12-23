namespace SXNG.Library;

public sealed record GameInstallation(
    Guid Id,
    string Title,
    string ExecutablePath,
    string? TitleId,
    string? Version,
    string? ArtworkPath,
    DateTimeOffset ImportedAt,
    bool IsFavorite = false,
    GameArtwork? Artwork = null);

public sealed record GameArtwork(string? TilePath, string? LandscapePath);

public sealed record ImportResult(
    IReadOnlyList<GameInstallation> Games,
    IReadOnlyList<GameInstallation> Imported,
    int Added,
    int SkippedFolders);
