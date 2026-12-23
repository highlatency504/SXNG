using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Media.Animation;

namespace SXNG.Launcher.Services;

public static class Motion
{
    private static readonly Windows.UI.ViewManagement.UISettings SystemSettings = new();

    internal static bool IsEnabled => App.Preferences.Animations && SystemSettings.AnimationsEnabled;

    public static DoubleAnimation Add(Storyboard sb, DependencyObject target, string path, double to,
        int ms = 260, double? from = null, bool dependent = false)
    {
        var a = new DoubleAnimation
        {
            To = to,
            From = from,
            Duration = TimeSpan.FromMilliseconds(IsEnabled ? ms : 0),
            EasingFunction = new CubicEase { EasingMode = EasingMode.EaseOut },
            EnableDependentAnimation = dependent,
        };
        Storyboard.SetTarget(a, target);
        Storyboard.SetTargetProperty(a, path);
        sb.Children.Add(a);
        return a;
    }

    public static void Fade(UIElement element, double to, int ms = 220)
    {
        var sb = new Storyboard();
        Add(sb, element, "Opacity", to, ms);
        sb.Begin();
    }
}
