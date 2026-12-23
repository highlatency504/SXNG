using System.Reflection.PortableExecutable;

namespace SXNG.Library;

internal static class GameDiscovery
{
    private const int ScanDepth = 3;
    private const int DirectoryLimit = 2000;

    internal static (IReadOnlyList<GameInstallation> Games, int SkippedFolders) Find(string input, CancellationToken token)
    {
        string path = Path.TrimEndingDirectorySeparator(Path.GetFullPath(input));
        FileAttributes attributes = File.GetAttributes(path);
        if (attributes.HasFlag(FileAttributes.ReparsePoint)) return ([], 0);
        if (!attributes.HasFlag(FileAttributes.Directory))
            return (FindFile(path, token), 0);

        var matches = new List<GameInstallation>();
        var queue = new Queue<(string Path, int Depth)>();
        queue.Enqueue((path, 0));
        int visited = 0;
        int skipped = 0;
        while (queue.TryDequeue(out var next))
        {
            token.ThrowIfCancellationRequested();
            if (++visited > DirectoryLimit)
            {
                skipped += 1 + queue.Count;
                break;
            }

            try
            {
                matches.AddRange(FindIn(next.Path, null, token));
                if (next.Depth >= ScanDepth) continue;

                var options = new EnumerationOptions
                {
                    IgnoreInaccessible = false,
                    AttributesToSkip = FileAttributes.ReparsePoint,
                };
                foreach (string child in Directory.EnumerateDirectories(next.Path, "*", options))
                {
                    token.ThrowIfCancellationRequested();
                    if (visited + queue.Count >= DirectoryLimit)
                    {
                        skipped++;
                        break;
                    }
                    queue.Enqueue((child, next.Depth + 1));
                }
            }
            catch (Exception exception) when (next.Depth > 0 && exception is (IOException or UnauthorizedAccessException))
            {
                skipped++;
            }
        }
        return (matches, skipped);
    }

    private static IReadOnlyList<GameInstallation> FindFile(string path, CancellationToken token)
    {
        string directory = Path.GetDirectoryName(path)!;
        var (root, manifest) = LocateManifest(path, directory, token);
        return FindIn(root, path, token, manifest).ToArray();
    }

    internal static GameInstallation UpgradeArtwork(GameInstallation game, CancellationToken token)
    {
        if (game.Artwork is not null || Path.GetDirectoryName(game.ExecutablePath) is not { } directory)
            return game;
        var (root, manifest) = LocateManifest(game.ExecutablePath, directory, token);
        return manifest is not null ? game with { Artwork = ReadArtwork(root, manifest), ArtworkPath = null } : game;
    }

    private static (string Root, GameManifest? Manifest) LocateManifest(string executable, string directory, CancellationToken token)
    {
        string? root = directory;
        for (int depth = 0; root is not null && depth <= ScanDepth; depth++, root = Path.GetDirectoryName(root))
        {
            token.ThrowIfCancellationRequested();
            var manifest = ReadManifest(root);
            if (manifest?.Executables.Any(name =>
                StringComparer.OrdinalIgnoreCase.Equals(ResolveMember(root, name), executable)) == true)
                return (root, manifest);
        }
        return (directory, null);
    }

    private static GameManifest? ReadManifest(string directory) =>
        ResolveMember(directory, "MicrosoftGame.config") is null ? null : GameManifest.Read(directory);

    private static IEnumerable<GameInstallation> FindIn(
        string directory, string? selectedFile, CancellationToken token, GameManifest? manifest = null)
    {
        manifest ??= selectedFile is null ? ReadManifest(directory) : null;
        IEnumerable<string> candidates = selectedFile is not null ? [selectedFile] :
            (manifest?.Executables ?? []).Select(name => ResolveMember(directory, name)).OfType<string>();
        var artwork = ReadArtwork(directory, manifest);

        foreach (string executable in candidates.Distinct(StringComparer.OrdinalIgnoreCase))
        {
            token.ThrowIfCancellationRequested();
            if (!Path.GetExtension(executable).Equals(".exe", StringComparison.OrdinalIgnoreCase) ||
                !IsAmd64Executable(executable))
                continue;

            string folderName = Path.GetFileName(Path.TrimEndingDirectorySeparator(directory));
            string title = manifest?.Title ?? (string.IsNullOrWhiteSpace(folderName)
                ? Path.GetFileNameWithoutExtension(executable) : folderName);
            yield return new GameInstallation(Guid.NewGuid(), title, executable, manifest?.TitleId,
                manifest?.Version, null, DateTimeOffset.UtcNow, Artwork: artwork);
        }
    }

    private static GameArtwork ReadArtwork(string directory, GameManifest? manifest)
    {
        string? tile = manifest?.TileImages.Select(name => ResolveImage(directory, name)).FirstOrDefault(path => path is not null);
        return new GameArtwork(tile, ResolveImage(directory, manifest?.LandscapeImage));
    }

    private static string? ResolveImage(string directory, string? relative)
    {
        string? path = ResolveMember(directory, relative);
        return path is not null && Path.GetExtension(path).ToLowerInvariant() is (".png" or ".jpg" or ".jpeg" or ".webp")
            ? path : null;
    }

    private static bool IsAmd64Executable(string path)
    {
        try
        {
            using var stream = File.OpenRead(path);
            using var image = new PEReader(stream);
            var headers = image.PEHeaders;
            return headers.CoffHeader.Machine == Machine.Amd64 && headers.PEHeader?.Magic == PEMagic.PE32Plus &&
                headers.IsExe && !headers.IsDll;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or BadImageFormatException)
        {
            return false;
        }
    }

    private static string? ResolveMember(string directory, string? relative)
    {
        if (relative is null || Path.IsPathRooted(relative) || relative.Contains(':')) return null;
        try
        {
            string path = Path.GetFullPath(relative, directory);
            string within = Path.GetRelativePath(directory, path);
            if (within is "." or ".." || within.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal) ||
                Path.IsPathRooted(within))
                return null;
            if (!File.Exists(path)) return null;
            for (string member = path; !StringComparer.OrdinalIgnoreCase.Equals(member, directory);
                member = Path.GetDirectoryName(member)!)
            {
                if (File.GetAttributes(member).HasFlag(FileAttributes.ReparsePoint)) return null;
            }
            return path;
        }
        catch (Exception exception) when (exception is ArgumentException or IOException or UnauthorizedAccessException or NotSupportedException)
        {
            return null;
        }
    }
}
