using SXNG.Launcher.Models;
using SXNG.Library;

namespace SXNG.Launcher.Services;

public sealed class GameLibrary(LibraryService service)
{
    public IReadOnlyList<Game> Games { get; private set; } = [];
    public IReadOnlyList<PlaySession> Sessions { get; } = [];
    public Game? LastPlayed => Sessions.FirstOrDefault()?.Game;
    public IEnumerable<Game> Favorites => Games.Where(game => game.IsFavorite);
    public IEnumerable<Game> RecentlyPlayed(int count) => Sessions.Select(session => session.Game).Distinct().Take(count);

    public async Task LoadAsync() => Update(await service.ListAsync());

    public async Task<ImportResult> ImportAsync(string path)
    {
        var result = await service.ImportAsync(path);
        Update(result.Games);
        return result;
    }

    public async Task SetFavoriteAsync(Game game) =>
        Update(await service.SetFavoriteAsync(game.Installation.Id, !game.IsFavorite));

    public Game? Find(Guid id) => Games.FirstOrDefault(game => game.Installation.Id == id);

    private void Update(IEnumerable<GameInstallation> games) =>
        Games = games.Select(installation => new Game(installation))
            .OrderBy(game => game.Title, StringComparer.CurrentCultureIgnoreCase)
            .ThenBy(game => game.Installation.ExecutablePath, StringComparer.OrdinalIgnoreCase).ToArray();
}
