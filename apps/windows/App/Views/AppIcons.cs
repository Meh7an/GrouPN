using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Storage;
using Windows.Storage.FileProperties;

namespace GrouPN.Views;

/// <summary>
/// An executable's icon as the shell draws it, for app rules and the app picker. Each image gets
/// its own bitmap read in the background (the shell caches the icons): one bitmap shared with a
/// dialog stops drawing once the dialog closes. A file that is gone has none, and its row shows
/// a glyph.
/// </summary>
public static class AppIcons
{
    private const uint Size = 32;

    public static ImageSource? For(string? path)
    {
        if (string.IsNullOrEmpty(path) || !File.Exists(path))
        {
            return null;
        }
        var image = new BitmapImage { DecodePixelWidth = (int)Size };
        _ = LoadAsync(image, path);
        return image;
    }

    private static async Task LoadAsync(BitmapImage image, string path)
    {
        try
        {
            var file = await StorageFile.GetFileFromPathAsync(path);
            using var thumbnail = await file.GetThumbnailAsync(
                ThumbnailMode.SingleItem,
                Size,
                ThumbnailOptions.UseCurrentScale);
            if (thumbnail is not null)
            {
                await image.SetSourceAsync(thumbnail);
            }
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException
            or ArgumentException or System.Runtime.InteropServices.COMException)
        {
            // The image stays empty.
        }
    }
}
