using System.ComponentModel;
using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace GrouPN.Views;

public sealed partial class AppAdaptersSection : UserControl
{
    public static readonly DependencyProperty AppsProperty = DependencyProperty.Register(
        nameof(Apps),
        typeof(AppAdaptersViewModel),
        typeof(AppAdaptersSection),
        new PropertyMetadata(null, OnAppsSet));

    // The app whose menu gets the focus back once the list is drawn again after its change.
    private string? _followApp;
    // The app whose adapters the open dialog saved.
    private string? _keptApp;
    // Whether the list was drawn again since the last change began.
    private bool _isRedrawn;

    public AppAdaptersSection()
    {
        InitializeComponent();
    }

    public AppAdaptersViewModel? Apps
    {
        get => (AppAdaptersViewModel?)GetValue(AppsProperty);
        set => SetValue(AppsProperty, value);
    }

    /// <summary>Opens the dialog for an app's adapters.</summary>
    public async Task ChangeAsync(AppAdaptersRow row)
    {
        if (Apps is { IsBusy: false } apps)
        {
            await ShowAsync(apps.CreateDialog(row.App, row.Name));
        }
    }

    public async Task RemoveAsync(AppAdaptersRow row)
    {
        if (Apps is { } apps)
        {
            _isRedrawn = false;
            await apps.RemoveAsync(row);
        }
    }

    private static void OnAppsSet(
        DependencyObject owner,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (AppAdaptersSection)owner;
        if (args.OldValue is AppAdaptersViewModel old)
        {
            old.Changed -= view.OnChanged;
            old.PropertyChanging -= view.OnAppsChanging;
            old.PropertyChanged -= view.OnAppsChanged;
        }
        if (args.NewValue is AppAdaptersViewModel apps)
        {
            apps.Changed += view.OnChanged;
            apps.PropertyChanging += view.OnAppsChanging;
            apps.PropertyChanged += view.OnAppsChanged;
        }
    }

    private async void OnAdd(object sender, RoutedEventArgs args)
    {
        if (Apps is { IsBusy: false } apps)
        {
            await ShowAsync(apps.CreateDialog());
        }
    }

    private async Task ShowAsync(AppAdaptersDialogViewModel model)
    {
        _isRedrawn = false;
        _keptApp = null;
        await new AppAdaptersDialog(model) { XamlRoot = XamlRoot }.ShowAsync();
        // Closing gave the focus back to the control that opened the dialog.
        if (_keptApp is { } app)
        {
            FocusApp(app);
        }
    }

    /// <summary>
    /// An app's adapters were kept or removed. The page may be hidden, when the change came from
    /// a rule: the Rules view says it then.
    /// </summary>
    private void OnChanged(object? sender, (string App, string Text) changed)
    {
        if (!Live.IsShown(AddButton))
        {
            return;
        }
        Live.Announce(AddButton, changed.Text, "GrouPNAppAdapters", important: false);
        _keptApp = changed.App;
        FocusApp(changed.App);
        _followApp = _isRedrawn ? null : changed.App;
    }

    /// <summary>The rows are about to be drawn again: the one that holds the focus keeps it.</summary>
    private void OnAppsChanging(object? sender, PropertyChangingEventArgs args)
    {
        if (args.PropertyName == nameof(AppAdaptersViewModel.Rows)
            && XamlRoot is { } root
            && FocusManager.GetFocusedElement(root) is DependencyObject focused
            && Ancestors.Find<AppAdaptersRowView>(focused) is { Row: { } row })
        {
            _followApp ??= row.App;
        }
    }

    /// <summary>
    /// The agent's status drew the rows again, which takes the focus from them. It can come
    /// before or after the agent's answer: the first one after it hands the focus back.
    /// </summary>
    private void OnAppsChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName != nameof(AppAdaptersViewModel.Rows))
        {
            return;
        }
        _isRedrawn = true;
        if (_followApp is { } app)
        {
            _followApp = null;
            FocusApp(app);
        }
    }

    /// <summary>Focuses the app's menu, or Add app… once the app is gone.</summary>
    private void FocusApp(string app) =>
        DispatcherQueue.TryEnqueue(() =>
        {
            // Rows drawn again just now are there only once laid out.
            List.UpdateLayout();
            if (Ancestors.Below<AppAdaptersRowView>(List, view => view.Row?.App == app) is { } row)
            {
                row.FocusMenu();
            }
            else
            {
                AddButton.Focus(FocusState.Programmatic);
            }
        });
}
