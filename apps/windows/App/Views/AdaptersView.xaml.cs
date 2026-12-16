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

    private string? _movedId;

    public AdaptersView()
    {
        InitializeComponent();
    }

    public AdaptersViewModel? Adapters
    {
        get => (AdaptersViewModel?)GetValue(AdaptersProperty);
        set => SetValue(AdaptersProperty, value);
    }

    public static InfoBarSeverity NoteSeverity(bool notApplied) =>
        notApplied ? InfoBarSeverity.Warning : InfoBarSeverity.Informational;

    /// <summary>
    /// A row's rule is about to change: the list the agent sends next is rebuilt, so focus goes
    /// back to that row's menu once it is.
    /// </summary>
    public void FollowFocus(string id) => _movedId = id;

    private static void OnAdaptersChanged(
        DependencyObject owner,
        DependencyPropertyChangedEventArgs args)
    {
        var view = (AdaptersView)owner;
        if (args.OldValue is AdaptersViewModel old)
        {
            old.Moved -= view.OnMoved;
            old.PropertyChanged -= view.OnPageChanged;
        }
        if (args.NewValue is AdaptersViewModel page)
        {
            page.Moved += view.OnMoved;
            page.PropertyChanged += view.OnPageChanged;
        }
    }

    /// <summary>A move went through: say the new place now, and follow the row once it moves.</summary>
    private void OnMoved(object? sender, (string Id, string Text) moved)
    {
        _movedId = moved.Id;
        Live.Announce(this, moved.Text, "GrouPNAdapterMoved", important: false);
    }

    /// <summary>
    /// The agent's next status reorders the rows: focus goes back to the moved row's menu, which
    /// the list's rebuild took it from.
    /// </summary>
    private void OnPageChanged(object? sender, PropertyChangedEventArgs args)
    {
        if (args.PropertyName != nameof(AdaptersViewModel.Rows) || _movedId is not { } id)
        {
            return;
        }
        DispatcherQueue.TryEnqueue(() =>
        {
            if (Ancestors.Below<AdapterRowView>(List, view => view.Row?.Id == id) is { } row)
            {
                _movedId = null;
                row.FocusMenu();
            }
        });
    }
}
