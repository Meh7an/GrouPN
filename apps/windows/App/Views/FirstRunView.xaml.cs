using System.Runtime.InteropServices;
using GrouPN.ViewModels;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage;

namespace GrouPN.Views;

public sealed partial class FirstRunView : UserControl
{
    public static readonly DependencyProperty ViewModelProperty = DependencyProperty.Register(
        nameof(ViewModel),
        typeof(FirstRunViewModel),
        typeof(FirstRunView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty HeadingProperty = DependencyProperty.Register(
        nameof(Heading),
        typeof(string),
        typeof(FirstRunView),
        new PropertyMetadata(""));

    public FirstRunView()
    {
        InitializeComponent();
    }

    public FirstRunViewModel? ViewModel
    {
        get => (FirstRunViewModel?)GetValue(ViewModelProperty);
        set => SetValue(ViewModelProperty, value);
    }

    /// <summary>
    /// "Set up GrouPN" on first run, "Import bundle" from More, "Add hub" or "Replace office"
    /// once a hub is there.
    /// </summary>
    public string Heading
    {
        get => (string)GetValue(HeadingProperty);
        set => SetValue(HeadingProperty, value);
    }

    public static Visibility IsChoose(FirstRunStep step) => Show(step == FirstRunStep.Choose);

    public static Visibility IsReview(FirstRunStep step) => Show(step == FirstRunStep.Review);

    public static Visibility IsFileError(FirstRunStep step) =>
        Show(step == FirstRunStep.FileError);

    private static Visibility Show(bool visible) =>
        visible ? Visibility.Visible : Visibility.Collapsed;

    private void OnDragOver(object sender, DragEventArgs args)
    {
        if (args.DataView.Contains(StandardDataFormats.StorageItems)
            && ViewModel is { IsWorking: false })
        {
            args.AcceptedOperation = DataPackageOperation.Copy;
        }
    }

    private async void OnDrop(object sender, DragEventArgs args)
    {
        if (ViewModel is not { } model || !args.DataView.Contains(StandardDataFormats.StorageItems))
        {
            return;
        }
        string? path;
        var deferral = args.GetDeferral();
        try
        {
            var items = await args.DataView.GetStorageItemsAsync();
            path = items.OfType<StorageFile>().FirstOrDefault()?.Path;
        }
        catch (COMException)
        {
            // The drag source withdrew its data; nothing was dropped.
            path = null;
        }
        finally
        {
            deferral.Complete();
        }
        if (path is not null)
        {
            await model.LoadAsync(await PickedFiles.ReadAsync(path));
        }
    }
}
