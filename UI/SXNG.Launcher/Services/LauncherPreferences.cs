using System.Text.Json;
using SXNG.Launcher.Models;

namespace SXNG.Launcher.Services;

internal sealed record LauncherPreferences
{
    private static string FilePath
    {
        get
        {
            string? dataDirectory = Environment.GetEnvironmentVariable("SXNG_DATA_DIRECTORY");
            return Path.Combine(string.IsNullOrWhiteSpace(dataDirectory)
                ? Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "SXNG")
                : dataDirectory, "launcher-settings.json");
        }
    }

    public string Language { get; init; } = "es";
    public bool UseGlass { get; init; } = true;
    public bool Animations { get; init; } = true;
    public Section StartupPage { get; init; } = Section.Home;
    public bool StartMaximized { get; init; }

    internal static LauncherPreferences Load()
    {
        try
        {
            var saved = JsonSerializer.Deserialize<LauncherPreferences>(File.ReadAllText(FilePath));
            if (saved is not null)
                return saved with
                {
                    Language = saved.Language == "en" ? "en" : "es",
                    StartupPage = saved.StartupPage == Section.Library ? Section.Library : Section.Home,
                };
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or JsonException)
        {
            // A missing or unreadable preferences file should not prevent the launcher from opening.
        }
        return new();
    }

    internal bool TrySave()
    {
        string path = FilePath;
        string temporary = $"{path}.{Guid.NewGuid():N}.tmp";
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllBytes(temporary, JsonSerializer.SerializeToUtf8Bytes(this));
            File.Move(temporary, path, overwrite: true);
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            try { File.Delete(temporary); }
            catch (Exception cleanupException) when (cleanupException is IOException or UnauthorizedAccessException) { }
            return false;
        }
    }
}
