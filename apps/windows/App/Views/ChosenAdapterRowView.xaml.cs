using GrouPN.ViewModels.Network;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;

namespace GrouPN.Views;

public sealed partial class ChosenAdapterRowView : UserControl
{
    public static readonly DependencyProperty RowProperty = DependencyProperty.Register(
        nameof(Row),
        typeof(ChosenAdapter),
        typeof(ChosenAdapterRowView),
        new PropertyMetadata(null));

    public ChosenAdapterRowView()
    {
        InitializeComponent();
    }

    public ChosenAdapter? Row
    {
        get => (ChosenAdapter?)GetValue(RowProperty);
        set => SetValue(RowProperty, value);
    }

    /// <summary>
    /// Focuses the button that moves the adapter up or down, the other one where that is off
    /// now, or Remove for the only adapter.
    /// </summary>
    public void FocusButton(bool up)
    {
        var (first, second) = up ? (UpButton, DownButton) : (DownButton, UpButton);
        if (!first.Focus(FocusState.Programmatic) && !second.Focus(FocusState.Programmatic))
        {
            FocusRemove();
        }
    }

    public void FocusRemove() => RemoveButton.Focus(FocusState.Programmatic);

    private void OnUp(object sender, RoutedEventArgs args) => Move(-1);

    private void OnDown(object sender, RoutedEventArgs args) => Move(1);

    private void OnUpKey(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args) =>
        MoveByKey(-1, args);

    private void OnDownKey(KeyboardAccelerator sender, KeyboardAcceleratorInvokedEventArgs args) =>
        MoveByKey(1, args);

    /// <summary>
    /// Every row has the same keys, and WinUI offers them to each in turn: only the row that
    /// holds the focus takes them.
    /// </summary>
    private void MoveByKey(int step, KeyboardAcceleratorInvokedEventArgs args)
    {
        if (FocusManager.GetFocusedElement(XamlRoot) is DependencyObject focused
            && ReferenceEquals(Ancestors.Find<ChosenAdapterRowView>(focused), this))
        {
            args.Handled = true;
            Move(step);
        }
    }

    private void OnRemove(object sender, RoutedEventArgs args)
    {
        if (Row is { } row)
        {
            Dialog()?.Remove(row.Id);
        }
    }

    private void Move(int step)
    {
        if (Row is { } row)
        {
            Dialog()?.Move(row.Id, step);
        }
    }

    private AppAdaptersDialog? Dialog() => Ancestors.Find<AppAdaptersDialog>(this);
}
