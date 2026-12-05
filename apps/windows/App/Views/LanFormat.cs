using Microsoft.UI.Xaml;

namespace GrouPN.Views;

/// <summary>Small functions the LAN pages' x:Bind expressions call.</summary>
public static class LanFormat
{
    public static Visibility IfText(string? text) =>
        string.IsNullOrEmpty(text) ? Visibility.Collapsed : Visibility.Visible;

    public static Visibility Unless(bool value) =>
        value ? Visibility.Collapsed : Visibility.Visible;
}
