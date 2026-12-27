using GrouPN.ViewModels.Admin;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace GrouPN.Views;

public sealed partial class HostFieldView : UserControl
{
    public static readonly DependencyProperty FieldProperty = DependencyProperty.Register(
        nameof(Field),
        typeof(HostField),
        typeof(HostFieldView),
        new PropertyMetadata(null));

    public static readonly DependencyProperty LabelProperty = DependencyProperty.Register(
        nameof(Label),
        typeof(string),
        typeof(HostFieldView),
        new PropertyMetadata(""));

    public HostFieldView()
    {
        InitializeComponent();
        SuggestBoxes.Label(HostBox, FieldLabel);
        SuggestBoxes.CloseDialogOnEscape(HostBox);
    }

    public HostField? Field
    {
        get => (HostField?)GetValue(FieldProperty);
        set => SetValue(FieldProperty, value);
    }

    public string Label
    {
        get => (string)GetValue(LabelProperty);
        set => SetValue(LabelProperty, value);
    }

    /// <summary>Opens the suggestions once they arrive, if the field has focus.</summary>
    public void ShowSuggestions()
    {
        if (HostBox.FocusState != FocusState.Unfocused)
        {
            HostBox.IsSuggestionListOpen = Field?.Suggestions.Count > 0;
        }
    }

    private void OnHostFocus(object sender, RoutedEventArgs args) =>
        HostBox.IsSuggestionListOpen = Field?.Suggestions.Count > 0;

    private void OnSuggestionChosen(
        AutoSuggestBox sender,
        AutoSuggestBoxSuggestionChosenEventArgs args)
    {
        if (Field is { } field && args.SelectedItem is string chosen)
        {
            field.Input = chosen;
        }
    }
}
