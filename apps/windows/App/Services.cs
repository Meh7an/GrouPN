using System.ComponentModel;
using System.Diagnostics;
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

/// <summary>The Windows App SDK file picker, which needs no package identity.</summary>
internal sealed class BundlePicker(Func<WindowId> owner) : IBundlePicker
{
    private const string BundleExtension = ".groupn";

    public async Task<PickedFile?> PickAsync()
    {
        var picker = new FileOpenPicker(owner())
        {
            SuggestedStartLocation = PickerLocationId.Downloads,
        };
        picker.FileTypeFilter.Add(BundleExtension);
        // Any file can be chosen, so a wrong one gets a reason instead of being hidden.
        picker.FileTypeFilter.Add("*");
        var result = await picker.PickSingleFileAsync();
        return result is null ? null : await BundleFiles.ReadAsync(result.Path);
    }
}

/// <summary>Reads a bundle file the user picked or dropped.</summary>
internal static class BundleFiles
{
    /// <summary>
    /// Reads at most one byte past <see cref="FirstRunViewModel.MaxBundleBytes"/>, so a large
    /// file is refused without being read whole. An unreadable file has no content.
    /// </summary>
    public static async Task<PickedFile> ReadAsync(string path)
    {
        var name = Path.GetFileName(path);
        try
        {
            await using var stream = File.OpenRead(path);
            var buffer = new byte[FirstRunViewModel.MaxBundleBytes + 1];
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
