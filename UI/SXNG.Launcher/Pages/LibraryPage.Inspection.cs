using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using SXNG.Launcher.Services;

namespace SXNG.Launcher.Pages;

public sealed partial class LibraryPage
{
    private CancellationTokenSource? _inspection;

    private async void Inspect_Click(object sender, RoutedEventArgs e)
    {
        if (_inspection is not null || _selection is not { } game) return;

        using var cancellation = new CancellationTokenSource();
        _inspection = cancellation;
        InspectButton.IsEnabled = false;
        try
        {
            UIElement content;
            try
            {
                var report = await ExecutableInspector.InspectAsync(game.Installation.ExecutablePath, cancellation.Token);
                content = InspectionContent(report);
            }
            catch (InspectionException exception)
            {
                content = InspectionErrorContent(exception);
            }

            if (!_ready || cancellation.IsCancellationRequested || XamlRoot is not { } root) return;
            var dialog = new ContentDialog
            {
                XamlRoot = root,
                Title = game.Title,
                Content = content,
                CloseButtonText = UiStrings.Text("Cerrar", "Close"),
                DefaultButton = ContentDialogButton.Close,
            };
            AutomationProperties.SetAutomationId(dialog, "ExecutableInspectionDialog");
            await dialog.ShowAsync();
        }
        catch (OperationCanceledException) when (cancellation.IsCancellationRequested) { }
        finally
        {
            _inspection = null;
            InspectButton.IsEnabled = _selection is not null;
        }
    }

    private static ScrollViewer InspectionContent(ExecutableInspection report)
    {
        var content = new StackPanel { Spacing = 10 };
        content.Children.Add(InspectionText(UiStrings.Text(
            "Inspección PE de solo lectura. Compatibilidad por verificar.",
            "Read-only PE inspection. Compatibility unverified.")));

        string tls = report.HasTls ? UiStrings.Text("Presente", "Present") : UiStrings.Text("Ausente", "Absent");
        content.Children.Add(InspectionText(UiStrings.Text(
            $"Arquitectura · {report.Architecture}\nEntrada (RVA) · 0x{report.EntryPointRva:X8}\nTLS · {tls}",
            $"Architecture · {report.Architecture}\nEntry point (RVA) · 0x{report.EntryPointRva:X8}\nTLS · {tls}")));

        content.Children.Add(InspectionText(UiStrings.Text($"Secciones ({report.Sections.Length})", $"Sections ({report.Sections.Length})")));
        content.Children.Add(InspectionText(UiStrings.Text("Nombre · RVA · Bytes en disco", "Name · RVA · On-disk bytes")));
        content.Children.Add(InspectionText(string.Join('\n', report.Sections.Select(section =>
            $"{section.Name,-8}  0x{section.VirtualAddress:X8}  {section.RawSize,10}")), monospace: true));

        content.Children.Add(InspectionText(UiStrings.Text($"Módulos importados ({report.Imports.Length})", $"Imported modules ({report.Imports.Length})")));
        content.Children.Add(InspectionText(report.Imports.Length == 0
            ? UiStrings.Text("Sin importaciones directas.", "No direct imports.")
            : string.Join('\n', report.Imports), monospace: report.Imports.Length > 0));

        return new ScrollViewer { MaxHeight = 380, Content = content };
    }

    private static StackPanel InspectionErrorContent(InspectionException exception)
    {
        string message = exception.Failure switch
        {
            InspectionFailure.RunnerUnavailable => UiStrings.Text("El inspector de SXNG no está disponible en esta compilación.", "The SXNG inspector is unavailable in this build."),
            InspectionFailure.TimedOut => UiStrings.Text("La inspección excedió el tiempo de espera.", "The inspection timed out."),
            InspectionFailure.ReadFailed => UiStrings.Text("No se pudo leer el ejecutable. Comprueba que siga en la ruta importada y sea accesible.", "Could not read the executable. Check that the imported path is still accessible."),
            InspectionFailure.UnsupportedArchitecture => UiStrings.Text("La arquitectura del ejecutable es incompatible con el inspector x64.", "The executable architecture is incompatible with the x64 inspector."),
            InspectionFailure.InvalidImage => UiStrings.Text("El archivo no cumple el formato PE32+ admitido por el inspector.", "The file is outside the PE32+ format supported by the inspector."),
            _ => UiStrings.Text("El inspector devolvió una respuesta inesperada.", "The inspector returned an unexpected response."),
        };
        var content = new StackPanel { Spacing = 8 };
        content.Children.Add(InspectionText(message));
        if (exception.Diagnostic is { } diagnostic)
            content.Children.Add(InspectionText($"{diagnostic.Phase} · {diagnostic.Message}"));
        return content;
    }

    private static TextBlock InspectionText(string text, bool monospace = false)
    {
        var block = new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
        if (monospace) block.FontFamily = new FontFamily("Consolas");
        return block;
    }
}
