using SXNG.Launcher.Services;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Navigation;
using SXNG.Launcher.Controls;
using SXNG.Launcher.Models;
using Windows.Foundation;
using Windows.UI;

namespace SXNG.Launcher.Pages;

public sealed partial class SessionsPage : Page
{
    private const int Step = 15;
    private Game? _last;

    public SessionsPage()
    {
        InitializeComponent();
        SizeChanged += LayoutChanged;
        Loaded += (_, _) => App.Shell.FocusInitial(ResumeButton);
    }

    private void LayoutChanged(object sender, SizeChangedEventArgs e)
    {
        bool wide = e.NewSize.Width >= 1450;
        PageLayout.Padding = wide ? new Thickness(40, 28, 40, 28) : new Thickness(28, 22, 28, 22);
        SessionDetailColumn.Width = wide
            ? new GridLength(Math.Clamp(e.NewSize.Width * 0.29, 400, 640))
            : new GridLength(1, GridUnitType.Star);
        ChartRow.Height = wide
            ? new GridLength(Math.Clamp(e.NewSize.Height * 0.40, 228, 400))
            : new GridLength(0.9, GridUnitType.Star);
        Grid.SetColumnSpan(ChartPanel, wide ? 1 : 2);
        Grid.SetColumnSpan(HistoryPanel, wide ? 2 : 1);
        Grid.SetRow(LastPanel, wide ? 1 : 2);
    }

    protected override void OnNavigatedTo(NavigationEventArgs e)
    {
        var library = App.Shell.Library;
        BuildChart(library.Sessions);

        HistoryList.Children.Clear();
        foreach (var session in library.Sessions.Take(6))
        {
            var minutes = new TextBlock
            {
                Text = $"{session.Minutes} min", FontSize = 13, Foreground = Tiles.Brush("SxTextPrimaryBrush"),
            };
            HistoryList.Children.Add(Tiles.ThumbRow(session.Game, 52, minutes, DayLabel(session.Start)));
        }

        _last = library.LastPlayed;
        ResumeButton.IsEnabled = _last is not null;
        LastPanel.Visibility = _last is null ? Visibility.Collapsed : Visibility.Visible;
        if (library.Sessions.Count == 0)
            HistoryList.Children.Add(new TextBlock
            {
                Text = UiStrings.Text("Todavía no hay sesiones", "No sessions yet"),
                Foreground = Tiles.Brush("SxTextSecondaryBrush"),
            });
        if (_last is not null)
        {
            LastArt.Background = _last.BannerBrush;
            LastTitle.Text = _last.Title;
            App.Shell.SetBackdrop(_last);
        }
    }

    private static string DayLabel(DateTimeOffset date)
    {
        int days = (DateTime.Today - date.Date).Days;
        if (days == 0) return UiStrings.Text("Hoy", "Today");
        if (days == 1) return UiStrings.Text("Ayer", "Yesterday");
        string name = date.ToString("dddd", UiStrings.Culture);
        return char.ToUpper(name[0], UiStrings.Culture) + name[1..];
    }

    private void BuildChart(IReadOnlyList<PlaySession> sessions)
    {
        Chart.Children.Clear();
        Chart.RowDefinitions.Clear();
        Chart.ColumnDefinitions.Clear();

        var today = DateTime.Today;
        var days = Enumerable.Range(0, 7).Select(i => today.AddDays(i - 6)).ToArray();
        var totals = days.Select(d => sessions.Where(s => s.Start.Date == d).Sum(s => s.Minutes)).ToArray();
        int minutes = totals.Sum();
        ChartPeriod.Text = UiStrings.Text($"{minutes / 60} h {minutes % 60:00} min · Últimos 7 días", $"{minutes / 60} h {minutes % 60:00} min · Last 7 days");
        int lines = Math.Max(2, (int)Math.Ceiling(totals.Max() / (double)Step));
        int max = lines * Step;

        Chart.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(58) });
        Chart.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        Chart.RowDefinitions.Add(new RowDefinition { Height = new GridLength(1, GridUnitType.Star) });
        Chart.RowDefinitions.Add(new RowDefinition { Height = new GridLength(25) });

        var axis = new Grid();
        var gridLines = new Grid();
        for (int i = 0; i < lines; i++)
        {
            axis.RowDefinitions.Add(new RowDefinition());
            gridLines.RowDefinitions.Add(new RowDefinition());

            var label = AxisLabel($"{max - i * Step} min");
            label.VerticalAlignment = VerticalAlignment.Top;
            label.Margin = new Thickness(0, -10, 14, 0);
            Grid.SetRow(label, i);
            axis.Children.Add(label);

            var line = new Border
            {
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x1C, 255, 255, 255)),
                BorderThickness = new Thickness(0, 1, 0, i == lines - 1 ? 1 : 0),
            };
            Grid.SetRow(line, i);
            gridLines.Children.Add(line);
        }
        var zero = AxisLabel("0 min");
        zero.VerticalAlignment = VerticalAlignment.Bottom;
        zero.Margin = new Thickness(0, 0, 14, -10);
        Grid.SetRow(zero, lines - 1);
        axis.Children.Add(zero);

        var bars = new Grid();
        var labels = new Grid();
        for (int i = 0; i < days.Length; i++)
        {
            bool isToday = i == days.Length - 1;
            bars.ColumnDefinitions.Add(new ColumnDefinition());
            labels.ColumnDefinitions.Add(new ColumnDefinition());

            var column = new Grid();
            column.RowDefinitions.Add(new RowDefinition { Height = new GridLength(max - totals[i], GridUnitType.Star) });
            column.RowDefinitions.Add(new RowDefinition
            {
                Height = totals[i] > 0 ? new GridLength(totals[i], GridUnitType.Star) : new GridLength(0),
            });
            var bar = new Border
            {
                Margin = new Thickness(10, 0, 10, 1),
                CornerRadius = new CornerRadius(6, 6, 0, 0),
                BorderThickness = new Thickness(1, 1, 1, 0),
                BorderBrush = isToday ? Tiles.Brush("SxAccentBrush") : Tiles.Brush("SxGlassStroke"),
                Background = isToday ? Tiles.Brush("SxAccentFill") : BarFill(),
            };
            ToolTipService.SetToolTip(bar, $"{totals[i]} min");
            Grid.SetRow(bar, 1);
            column.Children.Add(bar);
            Grid.SetColumn(column, i);
            bars.Children.Add(column);

            string name = days[i].ToString("ddd", UiStrings.Culture).TrimEnd('.');
            var day = new TextBlock
            {
                Text = char.ToUpper(name[0], UiStrings.Culture) + name[1..],
                FontSize = 12,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Bottom,
                FontWeight = isToday ? FontWeights.SemiBold : FontWeights.Normal,
                Foreground = Tiles.Brush(isToday ? "SxAccentBrush" : "SxTextSecondaryBrush"),
            };
            Grid.SetColumn(day, i);
            labels.Children.Add(day);
        }

        Grid.SetColumn(gridLines, 1);
        Grid.SetColumn(bars, 1);
        Grid.SetColumn(labels, 1);
        Grid.SetRow(labels, 1);
        Chart.Children.Add(axis);
        Chart.Children.Add(gridLines);
        Chart.Children.Add(bars);
        Chart.Children.Add(labels);
    }

    private static TextBlock AxisLabel(string text) => new()
    {
        Text = text, FontSize = 12, HorizontalAlignment = HorizontalAlignment.Right,
        Foreground = Tiles.Brush("SxTextSecondaryBrush"),
    };

    private static LinearGradientBrush BarFill() => new()
    {
        StartPoint = new Point(0, 0),
        EndPoint = new Point(0, 1),
        GradientStops =
        {
            new GradientStop { Color = Color.FromArgb(0x4D, 255, 255, 255), Offset = 0 },
            new GradientStop { Color = Color.FromArgb(0x14, 255, 255, 255), Offset = 1 },
        },
    };

    private void Resume_Click(object sender, RoutedEventArgs e)
    {
        if (_last is not null) App.Shell.Launch(_last);
    }
}
