using Microsoft.UI.Xaml;
using SXNG.Launcher.Services;
using SXNG.Library;

namespace SXNG.Launcher;

public partial class App : Application
{
    private Window? _window;
    internal static LauncherPreferences Preferences { get; private set; } = LauncherPreferences.Load();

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

    protected override async void OnLaunched(LaunchActivatedEventArgs args)
    {
        var library = new GameLibrary(new LibraryService(LauncherPreferences.DataDirectory));
        bool loaded = true;
        try { await library.LoadAsync(); }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or System.Text.Json.JsonException)
        {
            loaded = false;
        }

        var window = new MainWindow(library);
        _window = window;
        _window.Activate();
        if (!loaded)
            window.ShowNotice(UiStrings.Text("No se pudo leer el catálogo local.", "The local catalog could not be read."));
    }
}
