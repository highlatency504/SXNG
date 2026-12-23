using System.Xml;
using System.Xml.Linq;

namespace SXNG.Library;

internal sealed record GameManifest(
    string? Title, string? TitleId, string? Version, string[] TileImages, string? LandscapeImage, string[] Executables)
{
    internal static GameManifest? Read(string directory)
    {
        string path = Path.Combine(directory, "MicrosoftGame.config");
        if (!File.Exists(path)) return null;
        try
        {
            using var reader = XmlReader.Create(path, new XmlReaderSettings
            {
                DtdProcessing = DtdProcessing.Prohibit,
                XmlResolver = null,
                MaxCharactersInDocument = 1024 * 1024,
            });
            XElement? game = XDocument.Load(reader).Root;
            if (game?.Name.LocalName != "Game") return null;

            var visuals = Child(game, "ShellVisuals");
            string? title = Attribute(visuals, "DefaultDisplayName");
            return new GameManifest(
                title?.StartsWith("ms-resource:", StringComparison.OrdinalIgnoreCase) == true ? null : title,
                Value(Child(game, "TitleId")?.Value),
                Attribute(Child(game, "Identity"), "Version"),
                new[] { "Square480x480Logo", "Square150x150Logo", "StoreLogo", "Square44x44Logo" }
                    .Select(name => Attribute(visuals, name)).OfType<string>().ToArray(),
                Attribute(visuals, "SplashScreenImage"),
                Child(game, "ExecutableList")?.Elements()
                    .Where(element => element.Name.LocalName == "Executable")
                    .Select(element => Attribute(element, "Name"))
                    .OfType<string>().ToArray() ?? []);
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or XmlException)
        {
            return null;
        }
    }

    private static XElement? Child(XElement? element, string name) =>
        element?.Elements().FirstOrDefault(child => child.Name.LocalName == name);

    private static string? Attribute(XElement? element, string name) => Value(element?.Attribute(name)?.Value);

    private static string? Value(string? value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();
}
