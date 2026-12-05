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

    private void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row && Host()?.Rules is { } rules)
        {
            rules.RemoveCommand.Execute(row);
        }
    }

    private IRulesHost? Host() => Ancestors.Find<IRulesHost>(this);
}
