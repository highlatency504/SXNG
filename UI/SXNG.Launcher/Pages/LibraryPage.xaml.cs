using System.Globalization;
using System.Runtime.InteropServices;
using System.Text.Json;
using Microsoft.Windows.Storage.Pickers;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Navigation;
using SXNG.Launcher.Controls;
using SXNG.Launcher.Models;
using SXNG.Launcher.Services;

namespace SXNG.Launcher.Pages;

public sealed partial class LibraryPage : Page, IPadTarget
{
    private IReadOnlyList<Game> _visibleGames = [];
    private Game? _selection;
    private string _filter = "all";
    private bool _ready;
    private bool _focusPending = true;
    private bool _busy;

    public LibraryPage()
    {
        InitializeComponent();
        SizeChanged += LayoutChanged;
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e) => ArrangeLibrary(e.NewSize.Width);

    private void ArrangeLibrary(double width)
    {
        bool wide = width >= 1450;
        LibraryLayout.Padding = wide ? new Thickness(40, 28, 40, 28) : new Thickness(28, 22, 28, 22);
        LibraryLayout.ColumnSpacing = wide ? 20 : 0;
        double detailWidth = wide ? Math.Clamp(width * 0.19, 320, 392) : 0;
        int columns = Math.Clamp(App.Shell.Library.Games.Count, 3, 10);
        double galleryWidth = Math.Min(width - detailWidth - 120, columns * 188 + (columns - 1) * 12 + 6);
        DetailColumn.Width = new GridLength(detailWidth);
        GalleryColumn.Width = wide ? new GridLength(galleryWidth) : new GridLength(1, GridUnitType.Star);
        GalleryGutter.Width = wide ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        PosterLayout.MinItemWidth = wide ? 176 : 150;
        Grid.SetRow(SelectionBar, wide ? 2 : 3);
        Grid.SetColumn(SelectionBar, wide ? 1 : 0);
        Grid.SetColumnSpan(SelectionBar, wide ? 1 : 2);
        SelectionBar.VerticalAlignment = wide ? VerticalAlignment.Top : VerticalAlignment.Stretch;
        SelectionBar.Padding = new Thickness(wide ? 16 : 12);
        SelectionLayout.RowSpacing = wide ? 12 : 0;
        SelectionImageColumn.Width = new GridLength(wide ? 0 : 128);
        SelectionThumb.Height = wide ? 172 : 76;
        Grid.SetColumnSpan(SelectionThumb, wide ? 3 : 1);
        Grid.SetRow(SelectionCopy, wide ? 1 : 0);
        Grid.SetColumn(SelectionCopy, wide ? 0 : 1);
        Grid.SetColumnSpan(SelectionCopy, wide ? 3 : 1);
        Grid.SetRow(SelectionActions, wide ? 2 : 0);
        Grid.SetColumn(SelectionActions, wide ? 0 : 2);
        Grid.SetColumnSpan(SelectionActions, wide ? 3 : 1);
        SelectionSummary.TextWrapping = wide ? TextWrapping.Wrap : TextWrapping.NoWrap;
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        _ready = true;
        ApplyFilter();
        if (App.Shell.Library.Games.Count == 0)
            DispatcherQueue.TryEnqueue(() => App.Shell.FocusInitial(AddGameButton));
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e)
    {
        _ready = false;
        _inspection?.Cancel();
    }

    private void ApplyFilter()
    {
        string query = SearchBox.Text.Trim();
        var comparer = UiStrings.Culture.CompareInfo;
        var games = App.Shell.Library.Games
            .Where(game => _filter switch
            {
                "favorites" => game.IsFavorite,
                "playable" => game.Status == CompatStatus.Playable,
                _ => true,
            })
            .Where(game => comparer.IndexOf(game.Title, query, CompareOptions.IgnoreCase | CompareOptions.IgnoreNonSpace) >= 0)
            .ToList();

        _visibleGames = games;
        Game? preferred = App.Shell.SelectedGame;
        ShowSelection(preferred is not null && games.Contains(preferred) ? preferred : games.FirstOrDefault());
        Posters.ItemsSource = games;
        GameCount.Text = games.Count == 1 ? UiStrings.Text("1 juego", "1 game")
            : UiStrings.Text($"{games.Count} juegos", $"{games.Count} games");
        EmptyState.Visibility = games.Count == 0 ? Visibility.Visible : Visibility.Collapsed;
        bool hasGames = App.Shell.Library.Games.Count > 0;
        EmptyMessage.Text = hasGames
            ? UiStrings.Text("No hay juegos que coincidan", "No matching games")
            : UiStrings.Text("Tu biblioteca está vacía", "Your library is empty");
        ResetButton.Visibility = hasGames ? Visibility.Visible : Visibility.Collapsed;
    }

    private void ShowSelection(Game? game)
    {
        _selection = game;
        PlayButton.IsEnabled = DetailsButton.IsEnabled = game is not null;
        InspectButton.IsEnabled = game is not null && _inspection is null;
        SelectionBar.Visibility = game is null ? Visibility.Collapsed : Visibility.Visible;
        if (game is null) return;

        App.Shell.SelectedGame = game;
        SelectionThumb.Background = game.BannerBrush;
        SelectionTitle.Text = game.Title;
        SelectionSummary.Text = game.LocalizedSummary;
        SelectionStatus.Content = Tiles.StatusDot(game, size: 12);
        FavoriteButton.IsEnabled = !_busy;
        FavoriteIcon.Foreground = Tiles.Brush(game.IsFavorite ? "SxAccentBrush" : "SxTextSecondaryBrush");
        string favoriteAction = game.IsFavorite ? UiStrings.Text("Quitar de favoritos", "Remove from favorites")
            : UiStrings.Text("Añadir a favoritos", "Add to favorites");
        AutomationProperties.SetName(FavoriteButton, favoriteAction);
        ToolTipService.SetToolTip(FavoriteButton, favoriteAction);
        App.Shell.SetBackdrop(game);
    }

    private Game? GameOf(object sender) =>
        sender is FrameworkElement { Tag: string id } ? _visibleGames.FirstOrDefault(game => game.Id == id) : null;

    private void Posters_ElementPrepared(ItemsRepeater sender, ItemsRepeaterElementPreparedEventArgs args)
    {
        if (args.Element is not RadioButton poster) return;
        bool isSelected = _selection is not null && GameOf(poster) == _selection;
        poster.IsChecked = isSelected;
        if (!isSelected || !_focusPending) return;

        _focusPending = false;
        DispatcherQueue.TryEnqueue(() => App.Shell.FocusInitial(poster));
    }

    private void Poster_Checked(object sender, RoutedEventArgs e)
    {
        if (GameOf(sender) is { } game && game != _selection) ShowSelection(game);
    }

    private void Poster_GotFocus(object sender, RoutedEventArgs e)
    {
        if (sender is RadioButton poster) poster.IsChecked = true;
    }

    private void Poster_DoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (GameOf(sender) is { } game) App.Shell.Launch(game);
    }

    private void Filter_Checked(object sender, RoutedEventArgs e)
    {
        if (sender is not RadioButton { Tag: string tag } filter) return;
        _filter = tag;
        if (!_ready) return;
        if (FocusManager.GetFocusedElement(XamlRoot) is RadioButton { GroupName: "LibraryPosters" })
            filter.Focus(FocusState.Programmatic);
        ApplyFilter();
    }

    private void Search_TextChanged(object sender, TextChangedEventArgs e)
    {
        if (_ready) ApplyFilter();
    }

    private void Reset_Click(object sender, RoutedEventArgs e)
    {
        AllFilter.IsChecked = true;
        SearchBox.Text = string.Empty;
        SearchBox.Focus(FocusState.Programmatic);
    }

    private async void ImportFolder_Click(object sender, RoutedEventArgs e) =>
        await ImportAsync(async () => (await new FolderPicker(App.Shell.AppWindow.Id).PickSingleFolderAsync())?.Path);

    private async void ImportExecutable_Click(object sender, RoutedEventArgs e) =>
        await ImportAsync(async () =>
        {
            var picker = new FileOpenPicker(App.Shell.AppWindow.Id);
            picker.FileTypeFilter.Add(".exe");
            return (await picker.PickSingleFileAsync())?.Path;
        });

    private async Task ImportAsync(Func<Task<string?>> pick)
    {
        await WithLibraryOperationAsync(async () =>
        {
            if (await pick() is not { } path) return;
            var result = await App.Shell.Library.ImportAsync(path);
            if (result.Imported.Count == 0)
            {
                App.Shell.ShowNotice(result.SkippedFolders > 0
                    ? UiStrings.Text("Sin resultados. No se pudo revisar toda la carpeta.", "No results. The scan could not cover the entire folder.")
                    : UiStrings.Text("No se encontró un ejecutable x64 de juego reconocido.", "No recognized x64 game executable was found."));
                return;
            }

            App.Shell.SelectedGame = App.Shell.Library.Find(result.Imported[0].Id);
            if (_ready)
            {
                _focusPending = true;
                AllFilter.IsChecked = true;
                SearchBox.Text = string.Empty;
                ApplyFilter();
                ArrangeLibrary(ActualWidth);
            }

            string message = result.Added == 0
                ? UiStrings.Text("Instalaciones actualizadas.", "Installations updated.")
                : UiStrings.Text($"Juegos añadidos: {result.Added}.", $"Games added: {result.Added}.");
            if (result.SkippedFolders > 0)
                message += UiStrings.Text(" Parte de la carpeta quedó sin revisar.", " Part of the folder was not scanned.");
            App.Shell.ShowNotice(message);
        });
    }

    private async void Favorite_Click(object sender, RoutedEventArgs e)
    {
        if (_selection is not { } game) return;
        await WithLibraryOperationAsync(async () =>
        {
            await App.Shell.Library.SetFavoriteAsync(game);
            App.Shell.SelectedGame = App.Shell.Library.Find(game.Installation.Id);
            if (_ready) ApplyFilter();
        });
    }

    private async Task WithLibraryOperationAsync(Func<Task> operation)
    {
        if (_busy) return;
        _busy = true;
        AddGameButton.IsEnabled = FavoriteButton.IsEnabled = false;
        try { await operation(); }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException or JsonException or COMException)
        {
            App.Shell.ShowNotice(UiStrings.Text("No se pudo completar la operación. Revisa el acceso a la carpeta y al catálogo.",
                "The operation could not be completed. Check access to the folder and the catalog."));
        }
        finally
        {
            _busy = false;
            AddGameButton.IsEnabled = true;
            FavoriteButton.IsEnabled = _selection is not null;
        }
    }

    private void Details_Click(object sender, RoutedEventArgs e)
    {
        if (_selection is not null) App.Shell.Navigate(Section.Compatibility);
    }

    private void Launch_Click(object sender, RoutedEventArgs e)
    {
        if (_selection is { } game) App.Shell.Launch(game);
    }

    public bool HandlePad(PadAction action)
    {
        bool onPoster = FocusManager.GetFocusedElement(XamlRoot) is RadioButton { GroupName: "LibraryPosters" };
        switch (action)
        {
            case PadAction.Accept when onPoster && _selection is { } game:
                App.Shell.Launch(game);
                return true;
            case PadAction.Settings when _selection is not null:
                App.Shell.Navigate(Section.Compatibility);
                return true;
            default:
                return false;
        }
    }
}
