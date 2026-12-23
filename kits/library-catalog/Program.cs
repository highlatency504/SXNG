using System.Buffers.Binary;
using System.Text.Json;
using SXNG.Library;

static void Require(bool condition, string message)
{
    if (!condition) throw new InvalidOperationException(message);
}

var fixture = Environment.ProcessPath!;
var tempRoot = Path.GetFullPath(Path.GetTempPath());
var root = Path.Combine(tempRoot, "sxng-catalog-" + Guid.NewGuid().ToString("N"));
Directory.CreateDirectory(root);
try
{
    var data = Path.Combine(root, "data");
    var service = new LibraryService(data);
    Require((await service.ListAsync()).Count == 0, "Initial library");
    string package = Directory.CreateDirectory(Path.Combine(root, "games", "Fixture")).FullName;
    string folder = Directory.CreateDirectory(Path.Combine(package, "bin")).FullName;
    string exe = Path.Combine(folder, "synthetic.exe");
    File.Copy(fixture, exe);
    string undeclared = Path.Combine(package, "undeclared.exe");
    File.Copy(fixture, undeclared);
    string invalid = Path.Combine(folder, "invalid.exe");
    File.WriteAllText(invalid, "Not a PE");
    string wrongExtension = Path.Combine(folder, "synthetic.dat");
    File.Copy(fixture, wrongExtension);
    string wrongMachine = Path.Combine(folder, "other-machine.exe");
    byte[] otherPe = File.ReadAllBytes(fixture);
    int peOffset = BinaryPrimitives.ReadInt32LittleEndian(otherPe.AsSpan(0x3c, 4));
    BinaryPrimitives.WriteUInt16LittleEndian(otherPe.AsSpan(peOffset + 4, 2), 0xaa64);
    File.WriteAllBytes(wrongMachine, otherPe);
    string artwork = Path.Combine(package, "tile.png");
    string storeLogo = Path.Combine(package, "store.png");
    string landscape = Path.Combine(package, "landscape.png");
    File.WriteAllBytes(storeLogo, [1]);
    File.WriteAllBytes(landscape, [1]);
    File.WriteAllBytes(artwork, [1]);
    string manifest = Path.Combine(package, "MicrosoftGame.config");
    File.WriteAllText(manifest, """
        <Game xmlns="urn:fixture">
          <Identity Version="1.2.3.4"/>
          <TitleId>1234ABCD</TitleId>
          <ShellVisuals DefaultDisplayName="Fixture x64" StoreLogo="store.png" Square480x480Logo="tile.png" SplashScreenImage="landscape.png"/>
          <ExecutableList>
            <Executable Name="bin\synthetic.exe"/>
            <Executable Name="bin\invalid.exe"/>
            <Executable Name="bin\synthetic.dat"/>
            <Executable Name="bin\other-machine.exe"/>
          </ExecutableList>
        </Game>
        """);
    string standaloneFolder = Directory.CreateDirectory(Path.Combine(root, "games", "Standalone Fixture")).FullName;
    string standalone = Path.Combine(standaloneFolder, "launch.exe");
    File.Copy(fixture, standalone);
    string unrelated = Path.Combine(standaloneFolder, "unrelated.exe");
    File.Copy(fixture, unrelated);
    Require((await service.ImportAsync(invalid)).Added == 0, "Reject invalid PE");
    Require((await service.ImportAsync(wrongExtension)).Added == 0, "Reject non-EXE extension");
    Require((await service.ImportAsync(wrongMachine)).Added == 0, "Reject non-AMD64 PE");
    var scan = await service.ImportAsync(Path.Combine(root, "games") + Path.DirectorySeparatorChar);
    Require(scan.Added == 1, "Discover only valid declared executables during folder scans");
    var game = scan.Games.Single(item => item.ExecutablePath == exe);
    Require(game.Title == "Fixture x64" && game.TitleId == "1234ABCD" && game.Version == "1.2.3.4" && game.Artwork == new GameArtwork(artwork, landscape),
        "Manifest metadata");
    Require((await service.ImportAsync(standaloneFolder)).Imported.Count == 0, "Do not import arbitrary executables from an undeclared folder");
    var selected = await service.ImportAsync(standalone);
    Require(selected.Added == 1 && selected.Imported.Single() is { Title: "Standalone Fixture", TitleId: null, Version: null },
        "Allow a valid explicitly selected executable with a generic filename");
    var detached = await new LibraryService(Path.Combine(root, "detached")).ImportAsync(undeclared);
    Require(detached.Imported.Single() is { TitleId: null, Version: null, Artwork: { TilePath: null, LandscapePath: null } },
        "Do not attach metadata from a manifest that does not declare the selected executable");

    string legacyRoot = Directory.CreateDirectory(Path.Combine(root, "legacy")).FullName;
    string legacyPath = Path.Combine(legacyRoot, "game-library.json");
    var legacy = game with { Artwork = null, ArtworkPath = storeLogo, IsFavorite = true };
    File.WriteAllText(legacyPath, JsonSerializer.Serialize(new { Version = 1, Games = new[] { legacy } }));
    var legacyService = new LibraryService(legacyRoot);
    var upgraded = (await legacyService.ListAsync()).Single();
    Require(upgraded.Artwork == new GameArtwork(artwork, landscape) && upgraded.Id == game.Id && upgraded.IsFavorite,
        "Prefer the large icon, choose the separate landscape, and retain legacy identity");
    Require((await legacyService.SetFavoriteAsync(game.Id, false)).Single().Artwork == upgraded.Artwork,
        "Preserve the migrated images when updating favorites");
    File.Move(artwork, Path.Combine(package, "removed.png"));
    var withoutLargeIcon = await new LibraryService(Path.Combine(root, "fallback")).ImportAsync(exe);
    Require(withoutLargeIcon.Imported.Single().Artwork == new GameArtwork(storeLogo, landscape),
        "Use the next valid icon when the first declared path is unavailable");

    await service.SetFavoriteAsync(game.Id, true);
    File.WriteAllText(manifest, File.ReadAllText(manifest).Replace("Fixture x64", "Updated fixture"));
    var duplicate = await service.ImportAsync(exe);
    Require(duplicate.Added == 0 && duplicate.Imported.Single() is { Title: "Updated fixture", IsFavorite: true } updated &&
        updated.Id == game.Id && updated.ImportedAt == game.ImportedAt, "Refresh metadata and retain stable identity");
    Require((await new LibraryService(data).ListAsync()).Count == 2, "Catalog persists between service instances");

    var secondaryPath = Path.Combine(root, "concurrent");
    var imports = await Task.WhenAll(new LibraryService(secondaryPath).ImportAsync(exe),
        new LibraryService(secondaryPath).ImportAsync(exe), new LibraryService(secondaryPath).ImportAsync(standalone));
    Require(imports.Sum(result => result.Added) == 2 && (await new LibraryService(secondaryPath).ListAsync()).Count == 2,
        "Concurrent writers do not lose entries or add duplicates");

    File.WriteAllText(manifest, """
        <!DOCTYPE Game SYSTEM "file:///unavailable">
        <Game><TitleId>UNTRUSTED</TitleId><ExecutableList><Executable Name="bin\synthetic.exe"/></ExecutableList></Game>
        """);
    var invalidManifest = new LibraryService(Path.Combine(root, "invalid-manifest"));
    Require((await invalidManifest.ImportAsync(package)).Imported.Count == 0, "Reject DTD manifests during folder scans");
    Require((await invalidManifest.ImportAsync(exe)).Imported.Single() is { TitleId: null, Version: null },
        "Explicit selection remains available without using an invalid manifest");
    File.WriteAllText(manifest, """
        <Game><ExecutableList><Executable Name="..\Standalone Fixture\unrelated.exe"/></ExecutableList></Game>
        """);
    Require((await new LibraryService(Path.Combine(root, "escape")).ImportAsync(package)).Added == 0, "Reject escaped manifest path");

    string catalog = Path.Combine(data, "game-library.json");
    File.WriteAllText(catalog, "{bad json");
    try
    {
        await service.ImportAsync(standalone);
        throw new InvalidOperationException("Import should fail over an unreadable catalog");
    }
    catch (JsonException)
    {
        Require(File.ReadAllText(catalog) == "{bad json", "Do not replace corrupted catalog");
    }

    Console.WriteLine("OK: empty state, PE validation, folder and file import, metadata, favorites, persistence, concurrent writers, manifest paths and catalog recovery, artwork roles, legacy migration and fallback.");
}
finally
{
    if (string.Equals(Directory.GetParent(root)?.FullName.TrimEnd(Path.DirectorySeparatorChar),
        tempRoot.TrimEnd(Path.DirectorySeparatorChar), StringComparison.OrdinalIgnoreCase) &&
        Path.GetFileName(root).StartsWith("sxng-catalog-", StringComparison.Ordinal))
        Directory.Delete(root, recursive: true);
}
