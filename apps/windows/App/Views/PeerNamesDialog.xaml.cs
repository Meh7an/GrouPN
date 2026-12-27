using GrouPN.ViewModels.Admin;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using VirtualKey = Windows.System.VirtualKey;

namespace GrouPN.Views;

/// <summary>
/// Stays open while the names are signed and after a refusal, so nothing typed is lost; closes once
/// they are saved.
/// </summary>
public sealed partial class PeerNamesDialog : ContentDialog
{
    private readonly AdminPeersViewModel _peers;
    // The dialog has set its first focus.
    private bool _isOpen;

    public PeerNamesDialog(AdminPeersViewModel peers, PeerNamesForm form)
    {
        _peers = peers;
        Form = form;
        InitializeComponent();
        List.GettingFocus += OnListGettingFocus;
        form.Changed += OnChanged;
    }

    public PeerNamesForm Form { get; }

    /// <summary>
    /// An opening dialog looks for its first focus more than once. By the second time the names'
    /// buttons can work, and Enter would remove a name: it stays in the field.
    /// </summary>
    private void OnListGettingFocus(UIElement sender, GettingFocusEventArgs args)
    {
        if (!_isOpen && Form.HasRoom && args.Direction == FocusNavigationDirection.None)
        {
            args.TrySetNewFocusedElement(Field);
        }
    }

    private async void OnOpened(ContentDialog sender, ContentDialogOpenedEventArgs args)
    {
        FocusOn(null);
        DispatcherQueue.TryEnqueue(DispatcherQueuePriority.Low, () => _isOpen = true);
        await _peers.PrepareAsync(Form);
        if (Form.IsFull)
        {
            // There is no field, and the names' buttons work only now.
            FocusOn(null);
        }
    }

    /// <summary>
    /// The rows were drawn again, which takes the focus from the button pressed: after an addition
    /// it goes to the field, after a removal to the next name's button, else to the field.
    /// </summary>
    private void OnChanged(object? sender, (string? Focus, string Spoken) changed)
    {
        Live.Announce(List, changed.Spoken, "GrouPNPeerNames", important: false);
        FocusOn(changed.Focus);
    }

    /// <summary>
    /// Puts the focus on a name's Remove button, or with null in the field, once what shows now is
    /// laid out. With no room for another name there is no field: the first name takes it.
    /// </summary>
    private void FocusOn(string? name) =>
        DispatcherQueue.TryEnqueue(() =>
        {
            UpdateLayout();
            Control? target = name is null && !Form.IsFull
                ? Field
                : Ancestors.Below<Button>(
                    List, button => name is null || button.Tag as string == name);
            (target ?? Field).Focus(FocusState.Programmatic);
        });

    private void OnRemoveClick(object sender, RoutedEventArgs args)
    {
        if (sender is Button { Tag: string name })
        {
            Form.Remove(name);
        }
    }

    private void OnAddClick(object sender, RoutedEventArgs args) => Add();

    /// <summary>Enter adds the typed name; without one it is the dialog's, which saves.</summary>
    private void OnFieldKeyDown(object sender, KeyRoutedEventArgs args)
    {
        if (args.Key == VirtualKey.Enter && Form.CanAdd)
        {
            args.Handled = true;
            Add();
        }
    }

    private void Add()
    {
        if (!Form.Add())
        {
            FocusOn(null);
        }
    }

    private async void OnSaveClick(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await _peers.SaveNamesAsync(Form);
        if (args.Cancel)
        {
            FocusOn(Form.Refused);
        }
        deferral.Complete();
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (Form.IsSaving)
        {
            args.Cancel = true;
        }
    }
}
