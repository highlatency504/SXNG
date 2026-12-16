using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using SXNG.Launcher.Models;
using Windows.Foundation;
using Windows.UI;

namespace SXNG.Launcher.Controls;

/// <summary>Piezas reutilizables construidas en código (tarjetas de juego, filas, sombreados).</summary>
public static class Tiles
{
    public static Style Res(string key) => (Style)Application.Current.Resources[key];
    public static Brush Brush(string key) => (Brush)Application.Current.Resources[key];

    /// <summary>Degradado para que el texto sea legible sobre una imagen.</summary>
    public static LinearGradientBrush Shade(double fromY = 0.35, byte alpha = 0xD9, bool horizontal = false) => new()
    {
        StartPoint = horizontal ? new Point(0, 0) : new Point(0, fromY),
        EndPoint = horizontal ? new Point(1, 0) : new Point(0, 1),
        GradientStops =
        {
            new GradientStop { Color = Color.FromArgb(horizontal ? alpha : (byte)0, 6, 9, 12), Offset = 0 },
            new GradientStop { Color = Color.FromArgb(horizontal ? (byte)0 : alpha, 6, 9, 12), Offset = 1 },
        },
    };

    /// <summary>Fila con miniatura, título y un elemento opcional a la derecha.</summary>
    public static Button ThumbRow(Game game, double height, UIElement? trailing = null, string? subtitle = null, double thumbRatio = 1.5)
    {
        var grid = new Grid { ColumnSpacing = 10, Padding = new Thickness(5, 5, 10, 5) };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength((height - 10) * thumbRatio) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

        grid.Children.Add(new Border { CornerRadius = new CornerRadius(6), Background = game.BannerBrush });

        var text = new StackPanel { VerticalAlignment = VerticalAlignment.Center, Spacing = 2 };
        text.Children.Add(new TextBlock
        {
            Text = game.Title,
            FontSize = 14,
            FontWeight = Microsoft.UI.Text.FontWeights.SemiBold,
            Foreground = Brush("SxTextPrimaryBrush"),
            TextWrapping = TextWrapping.WrapWholeWords,
            MaxLines = 2,
            TextTrimming = TextTrimming.CharacterEllipsis,
        });
        if (subtitle is not null)
            text.Children.Add(new TextBlock { Text = subtitle, FontSize = 12, Foreground = Brush("SxTextSecondaryBrush"), TextTrimming = TextTrimming.CharacterEllipsis });
        Grid.SetColumn(text, 1);
        grid.Children.Add(text);

        if (trailing is FrameworkElement fe)
        {
            fe.VerticalAlignment = VerticalAlignment.Center;
            Grid.SetColumn(fe, 2);
            grid.Children.Add(fe);
        }

        var button = new Button
        {
            Style = Res("SxTileButtonStyle"),
            Height = height,
            HorizontalAlignment = HorizontalAlignment.Stretch,
            VerticalAlignment = VerticalAlignment.Top,
            Content = grid,
        };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetAutomationId(button, game.Id);
        AutomationName(button, game.Title);
        button.Click += (_, _) => App.Shell.Launch(game);
        return button;
    }

    public static StackPanel StatusDot(Game game, double size = 17, bool colorText = false)
    {
        var panel = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 7, VerticalAlignment = VerticalAlignment.Center };
        panel.Children.Add(new Microsoft.UI.Xaml.Shapes.Ellipse
        {
            Width = Math.Max(6, size * 0.55), Height = Math.Max(6, size * 0.55), Fill = game.StatusBrush, VerticalAlignment = VerticalAlignment.Center,
        });
        panel.Children.Add(new TextBlock
        {
            Text = game.StatusLabel,
            FontSize = size,
            Foreground = colorText ? game.StatusBrush : Brush("SxTextPrimaryBrush"),
            VerticalAlignment = VerticalAlignment.Center,
        });
        return panel;
    }

    private static void AutomationName(DependencyObject element, string name) =>
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(element, name);
}
