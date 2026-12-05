using System.ComponentModel;
using System.Diagnostics;
using GrouPN.Agent.V1;
using GrouPN.ViewModels;
using Microsoft.UI;
using Microsoft.Windows.Storage.Pickers;
using Windows.ApplicationModel.DataTransfer;

namespace GrouPN;

/// <summary>The system clipboard.</summary>
internal sealed class WindowsClipboard : IClipboard
{
    public void SetText(string text)
    {
        var package = new DataPackage();
        package.SetText(text);
        Clipboard.SetContent(package);
    }
}

/// <summary>
/// Opens a link with the user's default app. The shell runs it, which needs no package identity;
/// the app passes only the http and https links it builds itself.
/// </summary>
internal sealed class WindowsLauncher : ILauncher
{
    public Task<bool> OpenAsync(Uri uri)
    {
        try
        {
            using var process = Process.Start(
                new ProcessStartInfo(uri.AbsoluteUri) { UseShellExecute = true });
            return Task.FromResult(true);
        }
        catch (Exception error) when (error is Win32Exception or InvalidOperationException)
        {
            return Task.FromResult(false);
        }
    }
}

/// <summary>
/// The Windows App SDK file picker, which needs no package identity, offering files with
/// <paramref name="extension"/> first: ".groupn" for bundles, ".txt" for rules files.
/// </summary>
internal sealed class FilePicker(Func<WindowId> owner, string extension) : IFilePicker
{
    public const string BundleExtension = ".groupn";

    public const string RulesExtension = ".txt";

    public async Task<PickedFile?> PickAsync()
    {
        var picker = new FileOpenPicker(owner())
        {
            SuggestedStartLocation = PickerLocationId.Downloads,
        };
        picker.FileTypeFilter.Add(extension);
        // Any file can be chosen, so a wrong one gets a reason instead of being hidden.
        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        return result is null ? null : await PickedFiles.ReadAsync(result.Path);
    }
}

/// <summary>
/// Saves exported files with the Windows App SDK pickers. A bundle's bytes hold a device's keys,
/// so they go straight to the chosen files and nowhere else.
/// </summary>
internal sealed class FileSaver(Func<WindowId> owner) : IFileSaver
{
    public async Task<SaveResult> SaveAsync(IReadOnlyList<ExportedFile> files)
    {
        try
        {
            return files.Count == 1
                ? await SaveOneAsync(files[0])
                : await SaveIntoFolderAsync(files);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return SaveResult.Failed;
        }
    }

    private async Task<SaveResult> SaveOneAsync(ExportedFile file)
    {
        var name = Path.GetFileName(file.Name);
        var picker = new FileSavePicker(owner())
        {
            SuggestedStartLocation = PickerLocationId.Downloads,
            SuggestedFileName = Path.GetFileNameWithoutExtension(name),
        };
        var extension = Path.GetExtension(name);
        if (extension.Length > 0)
        {
            picker.FileTypeChoices.Add(extension, [extension]);
        }
        var result = await picker.PickSaveFileAsync();
        if (result is null)
        {
            return SaveResult.Cancelled;
        }
        await File.WriteAllBytesAsync(result.Path, file.Content.Memory);
        return SaveResult.Saved;
    }

    private async Task<SaveResult> SaveIntoFolderAsync(IReadOnlyList<ExportedFile> files)
    {
        var picker = new FolderPicker(owner())
        {
            SuggestedStartLocation = PickerLocationId.Downloads,
        };
        var folder = await picker.PickSingleFolderAsync();
        if (folder is null)
        {
            return SaveResult.Cancelled;
        }
        var paths = files
            .Select(file => Path.Combine(folder.Path, Path.GetFileName(file.Name)))
            .ToList();
        if (paths.Any(File.Exists))
        {
            return SaveResult.Exists;
        }
        foreach (var (file, path) in files.Zip(paths))
        {
            await using var stream = new FileStream(path, FileMode.CreateNew, FileAccess.Write);
            await stream.WriteAsync(file.Content.Memory);
        }
        return SaveResult.Saved;
    }
}

/// <summary>Reads a file the user picked or dropped.</summary>
internal static class PickedFiles
{
    /// <summary>
    /// Reads at most one byte past <see cref="PickedFile.MaxBytes"/>, so a large file is refused
    /// without being read whole. An unreadable file has no content.
    /// </summary>
    public static async Task<PickedFile> ReadAsync(string path)
    {
        var name = Path.GetFileName(path);
        try
        {
            await using var stream = File.OpenRead(path);
            var buffer = new byte[PickedFile.MaxBytes + 1];
            var read = await stream.ReadAtLeastAsync(
                buffer,
                buffer.Length,
                throwOnEndOfStream: false);
            return new PickedFile(name, buffer[..read]);
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            return new PickedFile(name, null);
        }
    }
}
