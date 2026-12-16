using Microsoft.UI.Xaml;
using SXNG.Launcher.Services;

namespace SXNG.Launcher;

public partial class App : Application
{
    private Window? _window;
    internal static LauncherPreferences Preferences { get; private set; } = LauncherPreferences.Load();

    /// <summary>Ventana principal: navegación, avisos, mando y biblioteca compartidos por las páginas.</summary>
    public static MainWindow Shell { get; set; } = null!;

    public App()
    {
        InitializeComponent();
    }

    internal static bool UpdatePreferences(LauncherPreferences preferences)
    {
        if (preferences == Preferences) return true;
        if (!preferences.TrySave()) return false;
        var previous = Preferences;
        Preferences = preferences;
        if (previous.Language != preferences.Language)
            ((UiStrings)Current.Resources["LauncherStrings"]).Refresh();
        if (previous.UseGlass != preferences.UseGlass)
            Shell.ApplyAppearance();
        return true;
    }

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        _window = new MainWindow();
        _window.Activate();
    }
}
