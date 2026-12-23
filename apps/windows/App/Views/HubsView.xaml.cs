using System.Collections.Specialized;
using System.Windows.Input;
using GrouPN.ViewModels;
using GrouPN.ViewModels.Hubs;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class HubsView : UserControl
{
    public static readonly DependencyProperty HubsProperty = DependencyProperty.Register(
        nameof(Hubs),
        typeof(HubsViewModel),
        typeof(HubsView),
        new PropertyMetadata(null, OnHubsChanged));

    public static readonly DependencyProperty AddHubProperty = DependencyProperty.Register(
        nameof(AddHub),
        typeof(ICommand),
        typeof(HubsView),
        new PropertyMetadata(null));

    private ContentDialog? _dialog;
    // The hub being removed and its place, whose row takes focus once the hub is gone.
    private (string Id, int Place)? _removing;

    public HubsView()
    {
        InitializeComponent();
    }

    public HubsViewModel? Hubs
    {
        get => (HubsViewModel?)GetValue(HubsProperty);
        set => SetValue(HubsProperty, value);
    }

    /// <summary>Add hub, which opens the import page.</summary>
    public ICommand? AddHub
    {
        get => (ICommand?)GetValue(AddHubProperty);
        set => SetValue(AddHubProperty, value);
    }

    /// <summary>Moves focus from <paramref name="row"/> to a neighbour; selects nothing.</summary>
    public void FocusNextTo(HubRow row, int step)
    {
        if (Hubs is { } hubs)
        {
            FocusPlace(hubs.Rows.IndexOf(row) + step);
        }
    }

    public async Task RenameAsync(HubRow row)
    {
        if (Hubs is not { } hubs || hubs.CreateRename(row) is not { } rename)
        {
            return;
        }
        await ShowAsync(hubs, new RenameHubDialog(rename, hubs.SaveRenameAsync));
        FocusMore(row.Id);
    }

    public async Task RemoveAsync(HubRow row)
    {
        if (Hubs is not { } hubs || hubs.CreateRemoval(row) is not { } removal)
        {
            return;
        }
        var body = new StackPanel { Spacing = 12 };
        body.Children.Add(Paragraph(removal.Body));
        if (removal.RulesNote is { } note)
        {
            body.Children.Add(Paragraph(note));
        }
        var answer = await ShowAsync(hubs, new ContentDialog
        {
            Style = (Style)Application.Current.Resources["DefaultContentDialogStyle"],
            Title = removal.Title,
            Content = body,
            PrimaryButtonText = removal.RemoveLabel,
            CloseButtonText = Strings.Cancel,
            // A destructive change is never the default; Enter cancels.
            DefaultButton = ContentDialogButton.Close,
        });
        FocusMore(row.Id);
        if (answer == ContentDialogResult.Primary)
        {
            _removing = (row.Id, hubs.Rows.IndexOf(row));
            await hubs.RemoveAsync(removal);
        }
    }

    private static TextBlock Paragraph(string text) =>
        new()
        {
            Text = text,
            TextWrapping = TextWrapping.WrapWholeWords,
            Style = (Style)Application.Current.Resources["BodyTextBlockStyle"],
        };

    private static void OnHubsChanged(
        DependencyObject owner,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (HubsView)owner;
        if (args.OldValue is HubsViewModel old)
        {
            old.DialogsClosed -= view.OnDialogsClosed;
            old.Finished -= view.OnFinished;
            old.Rows.CollectionChanged -= view.OnRowsChanged;
        }
        if (args.NewValue is HubsViewModel hubs)
        {
            hubs.DialogsClosed += view.OnDialogsClosed;
            hubs.Finished += view.OnFinished;
            hubs.Rows.CollectionChanged += view.OnRowsChanged;
        }
    }

    private async Task<ContentDialogResult> ShowAsync(HubsViewModel hubs, ContentDialog dialog)
    {
        dialog.XamlRoot = XamlRoot;
        _dialog = dialog;
        try
        {
            return await dialog.ShowAsync();
        }
        finally
        {
            _dialog = null;
            hubs.DialogClosed();
        }
    }

    private void OnDialogsClosed(object? sender, EventArgs args) => _dialog?.Hide();

    private void OnFinished(object? sender, string? refusal)
    {
        if (refusal is not null)
        {
            _removing = null;
        }
    }

    /// <summary>A removed row takes the focus with it, so the one that took its place gets it.</summary>
    private void OnRowsChanged(object? sender, NotifyCollectionChangedEventArgs args)
    {
        if (_removing is { } removing
            && Hubs is { } hubs
            && hubs.Rows.All(row => row.Id != removing.Id))
        {
            _removing = null;
            FocusPlace(removing.Place);
        }
    }

    // Low priority runs after the layout pass that places the rows, and after a closing dialog
    // or menu has given focus back on its own.
    private void FocusPlace(int place) =>
        DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () =>
        {
            if (Hubs is { Rows.Count: > 0 } hubs && Live.IsShown(List))
            {
                var id = hubs.Rows[Math.Clamp(place, 0, hubs.Rows.Count - 1)].Id;
                RowView(id)?.FocusRow();
            }
        });

    private void FocusMore(string id) =>
        DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () =>
        {
            if (Live.IsShown(List))
            {
                RowView(id)?.FocusMore();
            }
        });

    private HubRowView? RowView(string id) =>
        Ancestors.Below<HubRowView>(List, view => view.Row?.Id == id);
}
