using System.Text.Json;

namespace SXNG.Library;

internal sealed class GameCatalog(string directory)
{
    private const int Schema = 1;
    private readonly string _directory = Path.GetFullPath(directory);
    private string CatalogPath => Path.Combine(_directory, "game-library.json");

    private sealed record CatalogDocument(int Version, GameInstallation[] Games);

    internal async Task<IReadOnlyList<GameInstallation>> ReadAsync(CancellationToken token)
    {
        try
        {
            await using var input = new FileStream(CatalogPath, FileMode.Open, FileAccess.Read,
                FileShare.Read | FileShare.Delete, 4096, FileOptions.Asynchronous);
            var document = await JsonSerializer.DeserializeAsync<CatalogDocument>(input, cancellationToken: token)
                .ConfigureAwait(false);
            if (document is not { Version: Schema, Games: { } games } ||
                games.Any(entry => entry is null || entry.Id == Guid.Empty || string.IsNullOrWhiteSpace(entry.Title) ||
                    string.IsNullOrWhiteSpace(entry.ExecutablePath) || !Path.IsPathFullyQualified(entry.ExecutablePath)) ||
                games.Select(game => game.Id).Distinct().Count() != games.Length ||
                games.Select(game => game.ExecutablePath).Distinct(StringComparer.OrdinalIgnoreCase).Count() != games.Length)
                throw new InvalidDataException("Invalid game library format.");
            return games;
        }
        catch (Exception exception) when (exception is FileNotFoundException or DirectoryNotFoundException)
        {
            return [];
        }
    }

    internal async Task<FileStream> LockAsync(CancellationToken token)
    {
        Directory.CreateDirectory(_directory);
        string path = Path.Combine(_directory, "game-library.lock");
        for (int attempt = 0; ; attempt++)
        {
            token.ThrowIfCancellationRequested();
            try
            {
                return new FileStream(path, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None);
            }
            catch (IOException exception) when ((exception.HResult & 0xFFFF) == 32 && attempt < 30)
            {
                await Task.Delay(50, token).ConfigureAwait(false);
            }
        }
    }

    internal async Task WriteAsync(IReadOnlyList<GameInstallation> games, CancellationToken token)
    {
        string temporary = Path.Combine(_directory, $"game-library.{Guid.NewGuid():N}.tmp");
        try
        {
            await using (var output = new FileStream(temporary, FileMode.CreateNew, FileAccess.Write, FileShare.None,
                4096, FileOptions.Asynchronous))
            {
                await JsonSerializer.SerializeAsync(output, new CatalogDocument(Schema, [.. games]),
                    cancellationToken: token).ConfigureAwait(false);
                await output.FlushAsync(token).ConfigureAwait(false);
            }
            token.ThrowIfCancellationRequested();
            File.Move(temporary, CatalogPath, overwrite: true);
        }
        finally
        {
            try { File.Delete(temporary); }
            catch (Exception exception) when (exception is IOException or UnauthorizedAccessException) { }
        }
    }
}
