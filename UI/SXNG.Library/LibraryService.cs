namespace SXNG.Library;

public sealed class LibraryService(string dataDirectory)
{
    private readonly GameCatalog _catalog = new(dataDirectory);

    public async Task<IReadOnlyList<GameInstallation>> ListAsync(CancellationToken token = default)
    {
        var games = await _catalog.ReadAsync(token).ConfigureAwait(false);
        if (games.All(game => game.Artwork is not null)) return games;
        return await Task.Run(() => games.Select(game => GameDiscovery.UpgradeArtwork(game, token)).ToArray(), token)
            .ConfigureAwait(false);
    }

    public async Task<ImportResult> ImportAsync(string path, CancellationToken token = default)
    {
        var (detected, skipped) = await Task.Run(() => GameDiscovery.Find(path, token), token).ConfigureAwait(false);
        if (detected.Count == 0) return new ImportResult(await ListAsync(token).ConfigureAwait(false), [], 0, skipped);

        await using var gate = await _catalog.LockAsync(token).ConfigureAwait(false);
        var games = (await ListAsync(token).ConfigureAwait(false)).ToList();
        var imported = new List<GameInstallation>();
        int added = 0;
        foreach (var candidate in detected.DistinctBy(game => game.ExecutablePath, StringComparer.OrdinalIgnoreCase))
        {
            int index = games.FindIndex(game => StringComparer.OrdinalIgnoreCase.Equals(game.ExecutablePath, candidate.ExecutablePath));
            if (index < 0)
            {
                games.Add(candidate);
                imported.Add(candidate);
                added++;
            }
            else
            {
                var current = games[index];
                var updated = candidate with { Id = current.Id, ImportedAt = current.ImportedAt, IsFavorite = current.IsFavorite };
                games[index] = updated;
                imported.Add(updated);
            }
        }
        await _catalog.WriteAsync(games, token).ConfigureAwait(false);
        return new ImportResult(games, imported, added, skipped);
    }

    public async Task<IReadOnlyList<GameInstallation>> SetFavoriteAsync(Guid id, bool favorite, CancellationToken token = default)
    {
        await using var gate = await _catalog.LockAsync(token).ConfigureAwait(false);
        var games = (await ListAsync(token).ConfigureAwait(false)).ToArray();
        int index = Array.FindIndex(games, game => game.Id == id);
        if (index < 0) throw new InvalidOperationException("The installation is no longer in the library.");
        games[index] = games[index] with { IsFavorite = favorite };
        await _catalog.WriteAsync(games, token).ConfigureAwait(false);
        return games;
    }
}
