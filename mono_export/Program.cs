using AssetRipper.Assets;
using AssetRipper.Assets.Collections;
using AssetRipper.Export.Configuration;
using AssetRipper.Export.PrimaryContent;
using AssetRipper.Export.UnityProjects;
using AssetRipper.Import.Logging;
using AssetRipper.IO.Files;

namespace MonoExport;

internal static class Program
{
    private static void Main(string[] args)
    {
        if (args.Length != 2)
        {
            Console.Error.WriteLine("Usage: mono_export <game-folder> <output-dir>");
            Console.Error.WriteLine("  game-folder should be the game dir with KSP_x64_Data (or root containing it)");
            Environment.Exit(1);
        }

        string gamePath = Path.GetFullPath(args[0]);
        string outputDir = Path.GetFullPath(args[1]);
        Directory.CreateDirectory(outputDir);

        Logger.Add(new ConsoleLogger());
        Logger.LogSystemInformation("mono_export");
        Logger.Info(LogCategory.General, $"Game: {gamePath}");
        Logger.Info(LogCategory.General, $"Output: {outputDir}");

        FullConfiguration settings = new();
        ExportHandler handler = new(settings);
        AssetRipper.Processing.GameData data = handler.Load(new[] { gamePath }, LocalFileSystem.Instance);
        handler.Process(data);

        Logger.Info(LogCategory.General, $"Loaded bundle: {data.GameBundle.Name}");

        var exporter = new JsonContentExtractor();
        int written = 0;
        int skipped = 0;
        // Только MonoBehaviour из level0 (коллекция "level0" — именно эта сцена).
        var level0Collections = data.GameBundle.FetchAssetCollections()
            .Where(c => c.Name.Contains("level0"))
            .ToList();
        Logger.Info(LogCategory.General, $"Found {level0Collections.Count} level0 collections");
        foreach (AssetCollection coll in level0Collections)
        {
            Logger.Info(LogCategory.Export, $"Collection: {coll.Name}, {coll.Count} assets");
            foreach (IUnityObjectBase asset in coll)
            {
                if (asset.ClassID != 114)
                {
                    skipped++;
                    continue;
                }
                string safeName = string.Join("_", asset.GetBestName().Split(Path.GetInvalidFileNameChars()));
                string fileName = $"{asset.PathID}_{safeName}.json";
                string outPath = Path.Combine(outputDir, fileName);
                try
                {
                    exporter.Export(asset, outPath, LocalFileSystem.Instance);
                    written++;
                }
                catch (Exception ex)
                {
                    Logger.Error(LogCategory.Export, $"Failed to export {asset.PathID}: {ex.Message}");
                }
            }
        }
        Logger.Info(LogCategory.General, $"Exported {written} MonoBehaviours (skipped {skipped} others) to {outputDir}");
    }
}
