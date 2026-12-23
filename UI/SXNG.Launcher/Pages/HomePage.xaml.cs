using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Navigation;
using SXNG.Launcher.Controls;
using SXNG.Launcher.Models;
using SXNG.Launcher.Services;

namespace SXNG.Launcher.Pages;

public sealed partial class HomePage : Page
{
    private Game? _hero;

    public HomePage()
    {
        InitializeComponent();
        SizeChanged += LayoutChanged;
        Loaded += (_, _) => App.Shell.FocusInitial(ContinueButton);
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e)
    {
        bool wide = e.NewSize.Width >= 1450;
        double railWidth = wide ? Math.Clamp(e.NewSize.Width * 0.16, 300, 372) : 264;
        HeroPanel.Height = Math.Clamp(e.NewSize.Height * 0.43, 280, 500);
        FavoritesRail.Width = new GridLength(railWidth);
        DashboardRail.Width = new GridLength(wide ? railWidth : 0);
        Dashboard.ColumnSpacing = wide ? 16 : 0;
        Dashboard.Padding = wide ? new Thickness(40, 28, 40, 32) : new Thickness(28, 22, 28, 28);
        Grid.SetColumnSpan(RecentHeader, wide ? 1 : 2);
        Grid.SetColumnSpan(RecentRow, wide ? 1 : 2);
        Grid.SetColumnSpan(WeeklyPanel, wide ? 1 : 2);
        Grid.SetRowSpan(WeeklyPanel, wide ? 2 : 1);
        Grid.SetRow(WeeklyPanel, wide ? 2 : 4);
        Grid.SetColumn(WeeklyPanel, wide ? 1 : 0);
        Grid.SetRow(WeeklyButton, wide ? 1 : 0);
        Grid.SetColumn(WeeklyButton, wide ? 1 : 2);
        WeeklyButton.HorizontalAlignment = wide ? HorizontalAlignment.Left : HorizontalAlignment.Right;
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        var library = App.Shell.Library;
        _hero = library.LastPlayed ?? library.Games.FirstOrDefault();
        if (_hero is not null)
        {
            var lastSession = library.Sessions.FirstOrDefault(session => session.Game == _hero);
            HeroArt.Background = _hero.BannerBrush;
            HeroTitle.Text = _hero.Title;
            HeroContext.Text = lastSession is null ? UiStrings.Text("En tu biblioteca", "In your library") : UiStrings.Text("Última partida", "Last played");
            HeroMeta.Text = lastSession is null ? _hero.StatusLabel : UiStrings.Text($"Última sesión · {lastSession.Minutes} min", $"Last session · {lastSession.Minutes} min");
            ContinueLabel.Text = lastSession is null ? UiStrings.Text("Iniciar juego", "Launch game") : UiStrings.Text("Continuar", "Resume");
            App.Shell.SetBackdrop(_hero);
        }
        else
        {
            HeroArt.Background = null;
            HeroContext.Text = UiStrings.Text("Biblioteca", "Library");
            HeroTitle.Text = UiStrings.Text("Añade tu primer juego", "Add your first game");
            HeroMeta.Text = string.Empty;
            ContinueLabel.Text = UiStrings.Text("Abrir biblioteca", "Open library");
        }
        ContinueIcon.Template = (ControlTemplate)Application.Current.Resources[_hero is null ? "SxIconPlus" : "SxIconPlay"];
        AutomationProperties.SetName(ContinueButton, ContinueLabel.Text);

        FavoritesList.Children.Clear();
        foreach (var game in library.Favorites)
        {
            FavoritesList.Children.Add(Tiles.ThumbRow(game, 54, subtitle: game.StatusLabel));
        }
        if (FavoritesList.Children.Count == 0)
            FavoritesList.Children.Add(EmptyLabel(UiStrings.Text("Todavía no tienes favoritos.", "No favorites yet.")));

        RecentRow.Children.Clear();
        RecentRow.ColumnDefinitions.Clear();
        foreach (var game in library.RecentlyPlayed(3))
        {
            int column = RecentRow.ColumnDefinitions.Count;
            RecentRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            var session = library.Sessions.First(s => s.Game == game);
            var tile = Tiles.ThumbRow(game, 64, subtitle: UiStrings.Text($"{session.Minutes} min en la última sesión", $"{session.Minutes} min last session"));
            Grid.SetColumn(tile, column);
            RecentRow.Children.Add(tile);
        }
        if (RecentRow.Children.Count == 0)
            RecentRow.Children.Add(EmptyLabel(UiStrings.Text("Tus partidas recientes aparecerán aquí.", "Your recent sessions will appear here.")));

        var weeklySessions = library.Sessions.Where(session =>
            session.Start.Date >= DateTime.Today.AddDays(-6) && session.Start.Date <= DateTime.Today).ToList();
        int minutes = weeklySessions.Sum(session => session.Minutes);
        string sessionCount = weeklySessions.Count == 1 ? UiStrings.Text("1 partida", "1 session")
            : UiStrings.Text($"{weeklySessions.Count} partidas", $"{weeklySessions.Count} sessions");
        WeeklyActivity.Text = weeklySessions.Count > 0 ? $"{minutes / 60} h {minutes % 60:00} min · {sessionCount}"
            : UiStrings.Text("Aún no hay sesiones registradas.", "No sessions recorded yet.");

        App.Shell.PadStatusChanged += OnPadStatusChanged;
        UpdatePad();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e) =>
        App.Shell.PadStatusChanged -= OnPadStatusChanged;

    private static TextBlock EmptyLabel(string text) => new()
    {
        Text = text,
        TextWrapping = TextWrapping.Wrap,
        Foreground = Tiles.Brush("SxTextSecondaryBrush"),
    };

    private void OnPadStatusChanged(object? sender, EventArgs e) => UpdatePad();

    private void UpdatePad()
    {
        var pad = App.Shell.Pad;
        bool connected = pad.IsConnected;
        PadIcon.Template = (ControlTemplate)Application.Current.Resources[connected ? "SxIconGamepad" : "SxIconKeyboard"];
        PadIcon.Foreground = Tiles.Brush(connected ? "SxAccentBrush" : "SxTextSecondaryBrush");
        PadTitle.Text = connected ? UiStrings.Text("Mando conectado", "Controller connected") : UiStrings.Text("Teclado y ratón", "Keyboard and mouse");
        PadDetail.Text = connected
            ? pad.BatteryPercent() is int battery ? UiStrings.Text($"Batería · {battery} %", $"Battery · {battery}%")
                : UiStrings.Text("Batería no disponible", "Battery level unavailable")
            : UiStrings.Text("Sin mando conectado", "No controller connected");
    }

    private void Continue_Click(object sender, RoutedEventArgs e)
    {
        if (_hero is not null) App.Shell.Launch(_hero);
        else App.Shell.Navigate(Section.Library);
    }

    private void OpenSessions_Click(object sender, RoutedEventArgs e) => App.Shell.Navigate(Section.Sessions);

    private void OpenLibrary_Click(object sender, RoutedEventArgs e) => App.Shell.Navigate(Section.Library);
}
