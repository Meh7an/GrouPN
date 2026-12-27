using GrouPN.ViewModels.Status;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

/// <summary>
/// Stays open while the agent moves this device, and after a refusal so the number can be
/// changed; closes once the move is done.
/// </summary>
public sealed partial class AddressChangeDialog : ContentDialog
{
    public AddressChangeDialog(AddressChange change)
    {
        Change = change;
        InitializeComponent();
        SuggestBoxes.Label(HostBox, NewAddressLabel);
        SuggestBoxes.CloseDialogOnEscape(HostBox);
    }

    public AddressChange Change { get; }

    private async void OnLoaded(object sender, RoutedEventArgs args)
    {
        await Change.LoadAsync();
        if (HostBox.FocusState != FocusState.Unfocused)
        {
            HostBox.IsSuggestionListOpen = Change.Suggestions.Count > 0;
        }
    }

    private void OnHostFocus(object sender, RoutedEventArgs args) =>
        HostBox.IsSuggestionListOpen = Change.Suggestions.Count > 0;

    private void OnSuggestionChosen(
        AutoSuggestBox sender,
        AutoSuggestBoxSuggestionChosenEventArgs args) =>
        Change.Input = args.SelectedItem as string ?? Change.Input;

    private async void OnChangeClick(
        ContentDialog sender,
        ContentDialogButtonClickEventArgs args)
    {
        var deferral = args.GetDeferral();
        args.Cancel = !await Change.ChangeAsync();
        deferral.Complete();
        // A refusal turns Change address off, which moved focus to Cancel; the number to fix
        // is in the field.
        if (Change.HasFieldError)
        {
            HostBox.Focus(FocusState.Programmatic);
        }
    }

    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        // Closing mid-change would hide the agent's answer; Cancel works again once it is in.
        if (Change.IsChanging)
        {
            args.Cancel = true;
        }
    }
}
