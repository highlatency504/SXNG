using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Animation;
using Microsoft.UI.Xaml.Navigation;
using SXNG.Launcher.Controls;
using SXNG.Launcher.Models;
using SXNG.Launcher.Services;
using Windows.System;

namespace SXNG.Launcher.Pages;

public sealed partial class ControllerModePage : Page, IPadTarget
{
    private readonly record struct Slot(double X, double Y, double W, double H, double Opacity);

    private static readonly Slot[] Slots =
    [
        new(-460, 50, 426, 238, 0),
        new(38, 50, 426, 238, 1),
        new(483, 10, 707, 303, 1),
        new(1209, 50, 426, 238, 1),
        new(1706, 50, 426, 238, 0),
    ];

    private readonly List<CarouselCard> _cards = [];
    private IReadOnlyList<Game> _games = [];
    private int _selected;

    public ControllerModePage()
    {
        InitializeComponent();
        Loaded += (_, _) => App.Shell.FocusInitial(_games.Count > 0 ? PlayButton : EmptyLibraryButton);
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        _games = App.Shell.Library.Games;
        _selected = App.Shell.SelectedGame is { } selected ? Math.Max(0, _games.ToList().IndexOf(selected)) : 0;
        bool hasGames = _games.Count > 0;
        PlayButton.Visibility = SettingsButton.Visibility = hasGames ? Visibility.Visible : Visibility.Collapsed;
        EmptyLibraryButton.Visibility = hasGames ? Visibility.Collapsed : Visibility.Visible;
        PreviousButton.IsEnabled = NextButton.IsEnabled = _games.Count > 1;

        Carousel.Children.Clear();
        _cards.Clear();
        for (int i = 0; i < _games.Count; i++)
        {
            int index = i;
            var card = new CarouselCard(_games[i]);
            card.Tapped += (_, _) =>
            {
                if (index == _selected) Play();
                else Select(index);
            };
            _cards.Add(card);
            Carousel.Children.Add(card);
        }

        Layout(animate: false);
        ShowInfo(animate: false);

        App.Shell.PadStatusChanged += OnPadStatusChanged;
        UpdatePad();
    }

    protected override void OnNavigatedFrom(NavigationEventArgs e) =>
        App.Shell.PadStatusChanged -= OnPadStatusChanged;

    private void OnPadStatusChanged(object? sender, EventArgs e) => UpdatePad();

    private void UpdatePad()
    {
        bool connected = App.Shell.Pad.IsConnected;
        var pad = connected ? Visibility.Visible : Visibility.Collapsed;
        var keys = connected ? Visibility.Collapsed : Visibility.Visible;
        PadPill.Visibility = pad;
        PlayBadge.Visibility = SettingsBadge.Visibility = ExitBadge.Visibility = pad;
        PlayIcon.Visibility = SettingsIcon.Visibility = ExitKey.Visibility = keys;
        PadText.Text = UiStrings.Text("Mando conectado", "Controller connected");
        PadIcon.Foreground = Tiles.Brush("SxAccentBrush");
    }


    private void Select(int index)
    {
        if (_games.Count == 0) return;
        index = Math.Clamp(index, 0, _games.Count - 1);
        if (index == _selected) return;
        _selected = index;
        App.Shell.SelectedGame = _games[index];
        Layout(animate: true);
        ShowInfo(animate: true);
    }

    private void Layout(bool animate)
    {
        animate &= Motion.IsEnabled;
        var sb = new Storyboard();
        for (int i = 0; i < _cards.Count; i++)
        {
            int offset = Math.Clamp(i - _selected, -2, 2);
            var slot = Slots[offset + 2];
            var card = _cards[i];
            card.SetSelected(offset == 0);
            card.IsHitTestVisible = Math.Abs(offset) <= 1;
            Canvas.SetZIndex(card, 10 - Math.Abs(offset));

            if (animate)
            {
                Motion.Add(sb, card, "(Canvas.Left)", slot.X, 340);
                Motion.Add(sb, card, "(Canvas.Top)", slot.Y, 340);
                Motion.Add(sb, card, "Width", slot.W, 340, dependent: true);
                Motion.Add(sb, card, "Height", slot.H, 340, dependent: true);
                Motion.Add(sb, card, "Opacity", slot.Opacity, 340);
            }
            else
            {
                Canvas.SetLeft(card, slot.X);
                Canvas.SetTop(card, slot.Y);
                card.Width = slot.W;
                card.Height = slot.H;
                card.Opacity = slot.Opacity;
            }
        }
        if (animate) sb.Begin();
    }

    private void ShowInfo(bool animate)
    {
        StatusDot.Visibility = _games.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        if (_games.Count == 0)
        {
            GameTitle.Text = UiStrings.Text("Tu biblioteca está vacía", "Your library is empty");
            StatusText.Text = string.Empty;
            return;
        }
        var game = _games[_selected];
        GameTitle.Text = game.Title;
        StatusDot.Fill = game.StatusBrush;
        StatusText.Text = game.StatusLabel;
        App.Shell.SetBackdrop(game);

        if (!animate || !Motion.IsEnabled) return;
        var sb = new Storyboard();
        Motion.Add(sb, GameTitle, "Opacity", 1, 300, from: 0);
        Motion.Add(sb, InfoShift, "Y", 0, 300, from: 14);
        sb.Begin();
    }


    private void Play()
    {
        if (_games.Count > 0) App.Shell.Launch(_games[_selected]);
    }

    private void OpenSettings()
    {
        if (_games.Count == 0) return;
        App.Shell.ShowNotice(UiStrings.Text($"Ajustes de «{_games[_selected].Title}»: llegarán con la configuración por juego.",
            $"Settings for {_games[_selected].Title} will be available with per-game configuration."));
    }

    private void OpenLibrary_Click(object sender, RoutedEventArgs e) => App.Shell.Navigate(Section.Library);
    private void Play_Click(object sender, RoutedEventArgs e) => Play();
    private void Settings_Click(object sender, RoutedEventArgs e) => OpenSettings();
    private void Previous_Click(object sender, RoutedEventArgs e) => Select(_selected - 1);
    private void Next_Click(object sender, RoutedEventArgs e) => Select(_selected + 1);
    private void Exit_Click(object sender, RoutedEventArgs e) => App.Shell.ExitControllerMode();

    private void Page_PreviewKeyDown(object sender, KeyRoutedEventArgs e)
    {
        switch (e.Key)
        {
            case VirtualKey.Left or VirtualKey.A:
                Select(_selected - 1);
                e.Handled = true;
                break;
            case VirtualKey.Right or VirtualKey.D:
                Select(_selected + 1);
                e.Handled = true;
                break;
            case VirtualKey.Y:
                OpenSettings();
                e.Handled = true;
                break;
        }
    }

    public bool HandlePad(PadAction action)
    {
        switch (action)
        {
            case PadAction.Left or PadAction.PrevSection: Select(_selected - 1); return true;
            case PadAction.Right or PadAction.NextSection: Select(_selected + 1); return true;
            case PadAction.Up or PadAction.Down: return true;
            case PadAction.Accept when _games.Count > 0: Play(); return true;
            case PadAction.Settings: OpenSettings(); return true;
            default: return false;
        }
    }

    private sealed class CarouselCard : Grid
    {
        private readonly Border _frame;
        private readonly Border _halo;
        private readonly TextBlock _title;

        public CarouselCard(Game game)
        {
            _halo = new Border
            {
                Margin = new Thickness(-7),
                CornerRadius = new CornerRadius(24),
                BorderThickness = new Thickness(5),
                BorderBrush = new SolidColorBrush(Windows.UI.Color.FromArgb(0x40, 0x86, 0xE3, 0xB8)),
                Opacity = 0,
            };

            _title = new TextBlock
            {
                Text = game.Title,
                FontSize = 30,
                FontWeight = FontWeights.SemiBold,
                FontFamily = (FontFamily)Application.Current.Resources["SxDisplayFont"],
                Foreground = Tiles.Brush("SxTextPrimaryBrush"),
                VerticalAlignment = VerticalAlignment.Bottom,
                Margin = new Thickness(26, 0, 26, 20),
                TextTrimming = TextTrimming.CharacterEllipsis,
            };

            var layer = new Grid();
            layer.Children.Add(new Border { CornerRadius = new CornerRadius(14), Background = Tiles.Shade(0.45) });
            layer.Children.Add(_title);

            _frame = new Border
            {
                CornerRadius = new CornerRadius(17),
                BorderThickness = new Thickness(3),
                BorderBrush = Tiles.Brush("SxGlassStroke"),
                Child = new Border { CornerRadius = new CornerRadius(14), Background = game.BannerBrush, Child = layer },
            };

            Children.Add(_halo);
            Children.Add(_frame);
        }

        public void SetSelected(bool selected)
        {
            _frame.BorderBrush = selected ? Tiles.Brush("SxAccentBrush") : Tiles.Brush("SxGlassStroke");
            _halo.Opacity = selected ? 1 : 0;
            _title.FontSize = selected ? 36 : 29;
        }
    }
}
