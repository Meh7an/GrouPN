using GrouPN.ViewModels.Rules;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>The view that lists the rules and opens their dialogs.</summary>
public interface IRulesHost
{
    RulesViewModel? Rules { get; }

    /// <summary>Opens the edit dialog for <paramref name="row"/>; null opens Add rule.</summary>
    Task EditAsync(RuleRow? row);

    /// <summary>Opens the dialog for the own adapters of the app <paramref name="row"/> names.</summary>
    Task ShowAppAdaptersAsync(RuleRow row);
}

public sealed partial class RuleRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(RuleRow),
        typeof(RuleRowView),
        new PropertyMetadata(null));

    public RuleRowView()
    {
        InitializeComponent();
    }

    public RuleRow? Row
    {
        get => (RuleRow?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>An always rule that works has the solid tag.</summary>
    public static Visibility IsSolid(bool isAlways, bool isInactive) =>
        isAlways && !isInactive ? Visibility.Visible : Visibility.Collapsed;

    /// <summary>
    /// A long path is cut after two lines, unless a hub follows it: 0 shows every line.
    /// </summary>
    public static int DetailLines(RowHub hub) => hub.Through is null ? 2 : 0;

    private async void OnEdit(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.EditAsync(row);
        }
    }

    private void OnMove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Rules is { } rules)
        {
            rules.MoveCommand.Execute(row);
        }
    }

    private async void OnAppAdapters(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host() is { } host)
        {
            await host.ShowAppAdaptersAsync(row);
        }
    }

    private void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Rules is { } rules)
        {
            rules.RemoveCommand.Execute(row);
        }
    }

    private IRulesHost? Host() => Ancestors.Find<IRulesHost>(this);
}
