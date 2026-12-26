using System.ComponentModel;
using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class AdaptersView : UserControl
{
    public static readonly DependencyProperty AdaptersProperty = DependencyProperty.Register(
        nameof(Adapters),
        typeof(AdaptersViewModel),
        typeof(AdaptersView),
        new PropertyMetadata(null, OnAdaptersChanged));

    public static readonly DependencyProperty AppsProperty = DependencyProperty.Register(
        nameof(Apps),
        typeof(AppAdaptersViewModel),
        typeof(AdaptersView),
        new PropertyMetadata(null));

    private string? _followId;
    private bool _rebuilt;

    public AdaptersView()
    {
        InitializeComponent();
    }

    public AdaptersViewModel? Adapters
    {
        get => (AdaptersViewModel?)GetValue(AdaptersProperty);
        set => SetValue(AdaptersProperty, value);
    }

    /// <summary>The page's second part.</summary>
    public AppAdaptersViewModel? Apps
    {
        get => (AppAdaptersViewModel?)GetValue(AppsProperty);
        set => SetValue(AppsProperty, value);
    }

    public static InfoBarSeverity NoteSeverity(bool notApplied) =>
        notApplied ? InfoBarSeverity.Warning : InfoBarSeverity.Informational;

    /// <summary>
    /// Changes one row's rule or place. The agent's status rebuilds the list, which takes focus
    /// from the row's menu, and can come before or after the agent's answer: focus goes back to
    /// the row after every rebuild while the change runs, and after the first one past it when
    /// none came sooner. A change that did not happen follows nothing.
    /// </summary>
    public async Task ChangeAsync(string id, Func<AdaptersViewModel, Task<bool>> change)
    {
        if (Adapters is not { IsBusy: false } page)
        {
            return;
        }
        _followId = id;
        _rebuilt = false;
        var changed = await change(page);
        if (_followId == id && (!changed || _rebuilt))
        {
            _followId = null;
        }
    }

    private static void OnAdaptersChanged(
        DependencyObject owner,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (AdaptersView)owner;
        if (args.OldValue is AdaptersViewModel old)
        {
            old.Changed -= view.OnChanged;
            old.PropertyChanged -= view.OnPageChanged;
        }
        if (args.NewValue is AdaptersViewModel page)
        {
            page.Changed += view.OnChanged;
            page.PropertyChanged += view.OnPageChanged;
        }
    }

    /// <summary>
    /// A rule change or a move went through: say the rule now, from the list, which has a peer a
    /// screen reader hears where the page has none.
    /// </summary>
    private void OnChanged(object? sender, (string Id, string Text) changed) =>
        Live.Announce(List, changed.Text, "GrouPNAdapterChanged", important: false);

    /// <summary>
    /// The agent's status rebuilt the rows: focus goes back to the changed row's menu, which the
    /// rebuild took it from.
    /// </summary>
    private void OnPageChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName != nameof(AdaptersViewModel.Rows) || _followId is not { } id)
        {
            return;
        }
        _rebuilt = true;
        if (Adapters is not { IsBusy: true })
        {
            _followId = null;
        }
        DispatcherQueue.TryEnqueue(() =>
        {
            if (Ancestors.Below<AdapterRowView>(List, view => view.Row?.Id == id) is { } row)
            {
                row.FocusMenu();
            }
        });
    }
}
