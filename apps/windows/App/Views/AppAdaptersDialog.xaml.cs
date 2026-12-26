using System.ComponentModel;
using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>Goes from the app to its adapters, and stays open after a refused save.</summary>
public sealed partial class AppAdaptersDialog : ContentDialog
{
    private const int RemoveStep = 2;

    private AppAdaptersEditor? _followed;
    // Which button changes the list: -1 up, 1 down, RemoveStep, or 0 for Add adapter.
    private int _step;

    public AppAdaptersDialog(AppAdaptersDialogViewModel model)
    {
        Model = model;
        InitializeComponent();
        model.PropertyChanged += OnModelChanged;
        Follow();
    }

    public AppAdaptersDialogViewModel Model { get; }

    private async void OnOpened(ContentDialog sender, ContentDialogOpenedEventArgs args)
    {
        if (Model.IsChoosing)
        {
            await Chooser.StartAsync();
        }
        else
        {
            FocusOrder();
        }
    }

    private void OnModelChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName != nameof(AppAdaptersDialogViewModel.Editor))
        {
            return;
        }
        Follow();
        // The step that shows now is laid out first.
        DispatcherQueue.TryEnqueue(() =>
        {
            if (Model.IsChoosing)
            {
                Chooser.FocusSearch();
            }
            else
            {
                Live.Announce(Ordering, Model.Title, "GrouPNStep", important: false);
                FocusOrder();
            }
        });
    }

    private void Follow()
    {
        if (_followed is not null)
        {
            _followed.Changed -= OnChanged;
        }
        _followed = Model.Editor;
        if (_followed is not null)
        {
            _followed.Changed += OnChanged;
        }
    }

    /// <summary>Focus starts at Add adapter, or in the list while no more can be added.</summary>
    private void FocusOrder()
    {
        if (!AddButton.Focus(FocusState.Programmatic))
        {
            Ancestors.Below<ChosenAdapterRowView>(List, _ => true)?.FocusButton(up: false);
        }
    }

    /// <summary>
    /// A move, an addition or a removal rebuilt the rows, which takes focus from the button
    /// pressed: it goes back to the same adapter, or to the one that took a removed one's place.
    /// </summary>
    private void OnChanged(object? sender, (string Id, string Text) changed)
    {
        Live.Announce(AddButton, changed.Text, "GrouPNChosenAdapter", important: false);
        var step = _step;
        DispatcherQueue.TryEnqueue(() =>
        {
            if (step == 0 && AddButton.Focus(FocusState.Programmatic))
            {
                return;
            }
            var row = Ancestors.Below<ChosenAdapterRowView>(
                List,
                view => view.Row?.Id == changed.Id);
            if (row is null)
            {
                AddButton.Focus(FocusState.Programmatic);
            }
            else if (step == RemoveStep)
            {
                row.FocusRemove();
            }
            else
            {
                row.FocusButton(up: step < 0);
            }
        });
    }

    internal void Move(string id, int step)
    {
        _step = step;
        Model.Editor?.Move(id, step);
        _step = 0;
    }

    internal void Remove(string id)
    {
        _step = RemoveStep;
        Model.Editor?.Remove(id);
        _step = 0;
    }

    private void OnAddOpening(object sender, object args)
    {
        AddMenu.Items.Clear();
        foreach (var option in Model.Editor?.Options ?? [])
        {
            var item = new MenuFlyoutItem { Text = option.Label };
            item.Click += (_, _) => Model.Editor?.Add(option.Id);
            AddMenu.Items.Add(item);
        }
    }

    private async void OnGoOnClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await Model.GoOnAsync();
        deferral.Complete();
    }

    private void OnBackClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        args.Cancel = true;
        Model.GoBack();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Model.Editor is { IsSaving: true })
        {
            args.Cancel = true;
        }
    }

    private void OnClosed(ContentDialog sender, ContentDialogClosedEventArgs args) =>
        Model.Close();
}
