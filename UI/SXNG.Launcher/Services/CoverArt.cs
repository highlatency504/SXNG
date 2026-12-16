using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using SXNG.Launcher.Models;
using Windows.Foundation;
using Windows.UI;

namespace SXNG.Launcher.Services;

/// <summary>
/// Carátulas: busca Assets/Covers/{id}.poster.(png|jpg|webp) (vertical) y {id}.banner.* (horizontal)
/// junto al ejecutable. Si falta una, usa la otra; si faltan las dos, un degradado del color del juego.
/// </summary>
public static class CoverArt
{
    private static readonly string[] Extensions = [".png", ".jpg", ".jpeg", ".webp"];
    private static readonly Dictionary<string, BitmapImage?> Cache = new();
    private static string Folder => Path.Combine(AppContext.BaseDirectory, "Assets", "Covers");

    public static Brush Poster(Game g) => Make(Load(g.Id, "poster") ?? Load(g.Id, "banner"), g);
    public static Brush Banner(Game g) => Make(Load(g.Id, "banner") ?? Load(g.Id, "poster"), g);
    /// <summary>
    /// Fondo desenfocado sin dependencias: se decodifica la carátula a 64 px de ancho y XAML la amplía
    /// con filtrado bilineal, lo que da un desenfoque suave y barato. (El AcrylicBrush de la app no sirve
    /// aquí: con la ventana en acrílico toma el escritorio, no el contenido de la app.)
    /// </summary>
    public static ImageSource? Backdrop(Game g) =>
        Load(g.Id, "banner", decodeWidth: 64, cacheSuffix: ".blur") ?? Load(g.Id, "poster", decodeWidth: 64, cacheSuffix: ".blur");

    private static BitmapImage? Load(string id, string kind, int decodeWidth = 0, string cacheSuffix = "")
    {
        string key = $"{id}.{kind}";
        if (Cache.TryGetValue(key + cacheSuffix, out var cached)) return cached;

        BitmapImage? img = null;
        foreach (var ext in Extensions)
        {
            string path = Path.Combine(Folder, key + ext);
            if (File.Exists(path))
            {
                img = new BitmapImage { DecodePixelWidth = decodeWidth };
                img.UriSource = new Uri(path);
                break;
            }
        }
        Cache[key + cacheSuffix] = img;
        return img;
    }

    private static Brush Make(BitmapImage? img, Game g)
    {
        if (img is not null)
            return new ImageBrush { ImageSource = img, Stretch = Stretch.UniformToFill };

        return new LinearGradientBrush
        {
            StartPoint = new Point(0, 0),
            EndPoint = new Point(1, 1),
            GradientStops =
            {
                new GradientStop { Color = g.Accent, Offset = 0 },
                new GradientStop { Color = Color.FromArgb(255, 12, 16, 20), Offset = 1 },
            },
        };
    }
}
