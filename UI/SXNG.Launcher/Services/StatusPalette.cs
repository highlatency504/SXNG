using Microsoft.UI.Xaml.Media;
using SXNG.Launcher.Models;
using Windows.UI;

namespace SXNG.Launcher.Services;

public static class StatusPalette
{
    public static string Label(CompatStatus s) => s switch
    {
        CompatStatus.Playable => UiStrings.Text("Jugable", "Playable"),
        CompatStatus.Issues => UiStrings.Text("Con incidencias", "Has issues"),
        CompatStatus.MenusOnly => UiStrings.Text("Solo menús", "Menus only"),
        _ => UiStrings.Text("Sin verificar", "Untested"),
    };

    public static Color Color(CompatStatus s) => s switch
    {
        CompatStatus.Playable => Windows.UI.Color.FromArgb(255, 0x86, 0xE3, 0xB8),
        CompatStatus.Issues => Windows.UI.Color.FromArgb(255, 0xF2, 0xC2, 0x4B),
        CompatStatus.MenusOnly => Windows.UI.Color.FromArgb(255, 0xF0, 0x8E, 0x5A),
        _ => Windows.UI.Color.FromArgb(255, 0x9A, 0xA3, 0xA8),
    };

    public static Brush Brush(CompatStatus s) => new SolidColorBrush(Color(s));

    public static Brush Tint(CompatStatus s, byte alpha)
    {
        var c = Color(s);
        return new SolidColorBrush(Windows.UI.Color.FromArgb(alpha, c.R, c.G, c.B));
    }
}
