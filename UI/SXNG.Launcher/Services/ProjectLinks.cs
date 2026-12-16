using System.Text.Json;

namespace SXNG.Launcher.Services;

internal sealed record ProjectLinks(Uri? Donate, Uri? Project, string ProjectLabel)
{
    internal static ProjectLinks Load()
    {
        string path = Path.Combine(AppContext.BaseDirectory, "Assets", "ProjectLinks.json");
        try
        {
            using var stream = File.OpenRead(path);
            using var document = JsonDocument.Parse(stream);
            var root = document.RootElement;
            if (root.ValueKind == JsonValueKind.Object)
                return new(ReadHttps(root, "donate"), ReadHttps(root, "project"), ReadText(root, "projectLabel") ?? "Proyecto");
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or JsonException)
        {
            // The navigation remains usable if optional project links are absent or malformed.
        }
        return new(null, null, "Proyecto");
    }

    private static string? ReadText(JsonElement root, string key) =>
        root.TryGetProperty(key, out var value) && value.ValueKind == JsonValueKind.String
            ? value.GetString()
            : null;

    private static Uri? ReadHttps(JsonElement root, string key) =>
        Uri.TryCreate(ReadText(root, key), UriKind.Absolute, out var url) &&
        url.Scheme == Uri.UriSchemeHttps && !string.IsNullOrEmpty(url.Host) ? url : null;
}
