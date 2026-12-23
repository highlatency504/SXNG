using System.ComponentModel;
using System.Diagnostics;
using System.Text;
using System.Text.Json;

namespace SXNG.Launcher.Services;

internal sealed record ExecutableInspection(
    uint SchemaVersion,
    string Architecture,
    uint EntryPointRva,
    ExecutableSection[] Sections,
    string[] Imports,
    bool HasTls);

internal sealed record ExecutableSection(string Name, uint VirtualAddress, uint VirtualSize, uint RawOffset, uint RawSize, uint Characteristics);

internal sealed record InspectionDiagnostic(uint SchemaVersion, string Phase, string Message);

internal enum InspectionFailure
{
    RunnerUnavailable,
    TimedOut,
    InvalidResponse,
    ReadFailed,
    UnsupportedArchitecture,
    InvalidImage,
}

internal sealed class InspectionException(InspectionFailure failure, InspectionDiagnostic? diagnostic = null) : Exception
{
    public InspectionFailure Failure { get; } = failure;
    public InspectionDiagnostic? Diagnostic { get; } = diagnostic;
}

internal static class ExecutableInspector
{
    private const uint SchemaVersion = 1;

    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web)
    {
        RespectRequiredConstructorParameters = true,
        RespectNullableAnnotations = true,
    };

    public static async Task<ExecutableInspection> InspectAsync(string imagePath, CancellationToken cancellationToken)
    {
        string runnerPath = Path.Combine(AppContext.BaseDirectory, "sxng-runner.exe");
        if (!File.Exists(runnerPath)) throw new InspectionException(InspectionFailure.RunnerUnavailable);

        var start = new ProcessStartInfo(runnerPath)
        {
            UseShellExecute = false,
            CreateNoWindow = true,
            WorkingDirectory = AppContext.BaseDirectory,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
        };
        start.ArgumentList.Add("inspect");
        start.ArgumentList.Add(imagePath);

        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        timeout.CancelAfter(TimeSpan.FromSeconds(15));
        using var process = Start(start);
        try
        {
            var output = process.StandardOutput.ReadToEndAsync(timeout.Token);
            var error = process.StandardError.ReadToEndAsync(timeout.Token);
            await Task.WhenAll(output, error, process.WaitForExitAsync(timeout.Token)).ConfigureAwait(false);

            if (process.ExitCode == 0)
            {
                var report = JsonSerializer.Deserialize<ExecutableInspection>(await output.ConfigureAwait(false), JsonOptions);
                if (report is { SchemaVersion: SchemaVersion }) return report;
                throw new InspectionException(InspectionFailure.InvalidResponse);
            }

            var diagnostic = JsonSerializer.Deserialize<InspectionDiagnostic>(await error.ConfigureAwait(false), JsonOptions);
            if (diagnostic is not { SchemaVersion: SchemaVersion })
                throw new InspectionException(InspectionFailure.InvalidResponse);

            throw new InspectionException(process.ExitCode switch
            {
                3 => InspectionFailure.ReadFailed,
                4 => InspectionFailure.UnsupportedArchitecture,
                5 => InspectionFailure.InvalidImage,
                _ => InspectionFailure.InvalidResponse,
            }, diagnostic);
        }
        catch (OperationCanceledException)
        {
            Stop(process);
            cancellationToken.ThrowIfCancellationRequested();
            throw new InspectionException(InspectionFailure.TimedOut);
        }
        catch (IOException)
        {
            Stop(process);
            throw new InspectionException(InspectionFailure.ReadFailed);
        }
        catch (JsonException)
        {
            throw new InspectionException(InspectionFailure.InvalidResponse);
        }
    }

    private static Process Start(ProcessStartInfo start)
    {
        try
        {
            return Process.Start(start) ?? throw new InspectionException(InspectionFailure.RunnerUnavailable);
        }
        catch (Win32Exception)
        {
            throw new InspectionException(InspectionFailure.RunnerUnavailable);
        }
    }

    private static void Stop(Process process)
    {
        try { process.Kill(); }
        catch (InvalidOperationException) { }
        catch (Win32Exception) when (process.HasExited) { }
    }
}
