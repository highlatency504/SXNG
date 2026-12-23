using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SXNG.Launcher.Models;
using Windows.Foundation;
using Windows.UI;

namespace SXNG.Launcher.Services;

public static class CoverArt
{
    private static readonly Dictionary<(string Path, int Width), BitmapImage> Cache = new();

    public static Brush Poster(Game game) => Make(Load(game.Installation.Artwork?.TilePath ?? game.Installation.ArtworkPath, 480), game);
    public static Brush Banner(Game game) => Make(Load(game.Installation.Artwork?.LandscapePath, 1600), game);
    public static ImageSource? Backdrop(Game game) => Load(game.Installation.Artwork?.LandscapePath, 192);

    private static BitmapImage? Load(string? path, int width)
    {
        if (path is null || !File.Exists(path)) return null;
        var key = (path, width);
        if (Cache.TryGetValue(key, out var image)) return image;
        image = new BitmapImage { DecodePixelWidth = width, UriSource = new Uri(path) };
        Cache.Add(key, image);
        return image;
    }

    private static Brush Make(BitmapImage? img, Game game)
    {
        if (img is not null)
            return new ImageBrush { ImageSource = img, Stretch = Stretch.Uniform };

        return new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(1, 1),
            GradientStops =
            {
                new GradientStop { Color = game.Accent, Offset = 0 },
                new GradientStop { Color = Color.FromArgb(255, 12, 16, 20), Offset = 1 },
            },
        };
    }
}
