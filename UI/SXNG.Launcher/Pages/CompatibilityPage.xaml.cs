using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Navigation;
using SXNG.Launcher.Controls;
using SXNG.Launcher.Models;
using SXNG.Launcher.Services;

namespace SXNG.Launcher.Pages;

public sealed partial class CompatibilityPage : Page, IPadTarget
{
    private string _filter = "all";
    private Game? _selection;

    public CompatibilityPage()
    {
        InitializeComponent();
        SizeChanged += LayoutChanged;
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e)
    {
        bool wide = e.NewSize.Width >= 1450;
        PageLayout.Padding = wide ? new Thickness(40, 28, 40, 28) : new Thickness(28, 22, 28, 22);
        CompatDetailColumn.Width = new GridLength(wide ? Math.Clamp(e.NewSize.Width * 0.26, 360, 500) : 304);
        DetailArt.Height = wide ? 208 : 140;
    }

    protected override void OnNavigatedTo(NavigationEventArgs e) => BuildRows(focusSelected: true);

    private void BuildRows(bool focusSelected)
    {
        Rows.Children.Clear();
        var games = App.Shell.Library.Games.Where(g => _filter switch
        {
            "playable" => g.Status == CompatStatus.Playable,
            "issues" => g.Status is CompatStatus.Issues or CompatStatus.MenusOnly,
            _ => true,
        }).ToList();

        RadioButton? selectedRow = null;
        foreach (var game in games)
        {
            var row = CreateRow(game);
            Rows.Children.Add(row);
            if (game == App.Shell.SelectedGame) selectedRow = row;
        }

        selectedRow ??= Rows.Children.FirstOrDefault() as RadioButton;
        if (selectedRow is null)
        {
            _selection = null;
            DetailPanel.Visibility = Visibility.Collapsed;
            CompatPlay.IsEnabled = false;
            Rows.Children.Add(new TextBlock
            {
                Text = App.Shell.Library.Games.Count == 0 ? UiStrings.Text("Tu biblioteca está vacía", "Your library is empty")
                    : UiStrings.Text("No hay juegos con este estado.", "No games match this status."),
                Margin = new Thickness(10),
                Foreground = Tiles.Brush("SxTextSecondaryBrush"),
            });
            return;
        }
        DetailPanel.Visibility = Visibility.Visible;
        CompatPlay.IsEnabled = true;
        selectedRow.IsChecked = true;
        if (focusSelected) DispatcherQueue.TryEnqueue(() => App.Shell.FocusInitial(selectedRow));
    }

    private RadioButton CreateRow(Game game)
    {
        var grid = new Grid { ColumnSpacing = 8 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(58) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(112) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(130) });

        grid.Children.Add(new Border
        {
            Width = 58, Height = 36, CornerRadius = new CornerRadius(6),
            HorizontalAlignment = HorizontalAlignment.Left, Background = game.PosterBrush,
        });

        var title = new TextBlock
        {
            Text = game.Title, FontSize = 14, FontWeight = FontWeights.SemiBold,
            VerticalAlignment = VerticalAlignment.Center, TextTrimming = TextTrimming.CharacterEllipsis,
            Foreground = Tiles.Brush("SxTextPrimaryBrush"),
        };
        Grid.SetColumn(title, 1);
        grid.Children.Add(title);

        var status = Tiles.StatusDot(game, 12, colorText: game.Status is CompatStatus.Issues or CompatStatus.MenusOnly);
        Grid.SetColumn(status, 2);
        grid.Children.Add(status);

        var date = new TextBlock
        {
            Text = game.LastTestedLabel, FontSize = 12, VerticalAlignment = VerticalAlignment.Center,
            Foreground = Tiles.Brush("SxTextPrimaryBrush"),
        };
        Grid.SetColumn(date, 3);
        grid.Children.Add(date);

        var row = new RadioButton
        {
            Style = Tiles.Res("SxSelectableItemStyle"),
            GroupName = "CompatRows",
            Padding = new Thickness(10, 5, 10, 5),
            Content = grid,
            Tag = game.Id,
        };
        AutomationProperties.SetAutomationId(row, $"Compat-{game.Id}");
        AutomationProperties.SetName(row, $"{game.Title}, {game.StatusLabel}");
        ToolTipService.SetToolTip(row, game.Title);
        row.Checked += (_, _) => ShowDetail(game);
        row.GotFocus += (_, _) => row.IsChecked = true;
        row.DoubleTapped += (_, _) => App.Shell.Launch(game);
        return row;
    }

    private void ShowDetail(Game game)
    {
        _selection = game;
        App.Shell.SelectedGame = game;
        App.Shell.SetBackdrop(game);
        DetailArt.Background = game.BannerBrush;
        DetailTitle.Text = game.Title;
        DetailDot.Fill = game.StatusBrush;
        DetailStatus.Text = game.StatusLabel;
        DetailStatus.Foreground = game.StatusBrush;
        DetailPill.BorderBrush = game.StatusBrush;
        DetailPill.Background = StatusPalette.Tint(game.Status, 0x22);
        DetailSummary.Text = game.LocalizedSummary;
        DetailNotes.Text = game.LocalizedNotes;
        var metadata = new List<string>();
        if (game.Installation.Version is { } version)
            metadata.Add(UiStrings.Text($"Versión {version}", $"Version {version}"));
        if (game.Installation.TitleId is { } id) metadata.Add($"Title ID {id}");
        DetailVersion.Text = string.Join(" · ", metadata);
        DetailVersion.Visibility = metadata.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        DetailExecutable.Text = game.Installation.ExecutablePath;
    }

    private void Filter_Checked(object sender, RoutedEventArgs e)
    {
        if (sender is not RadioButton { Tag: string tag }) return;
        _filter = tag;
        if (Rows is not null && DetailPanel is not null) BuildRows(focusSelected: false);
    }

    private void Launch_Click(object sender, RoutedEventArgs e) => App.Shell.Launch(_selection);

    public bool HandlePad(PadAction action)
    {
        if (action == PadAction.Accept &&
            FocusManager.GetFocusedElement(XamlRoot) is RadioButton { GroupName: "CompatRows" })
        {
            App.Shell.Launch(_selection);
            return true;
        }
        return false;
    }
}
