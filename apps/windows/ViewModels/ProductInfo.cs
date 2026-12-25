using System.Globalization;

namespace GrouPN.ViewModels;

/// <summary>
/// The product name, in the one place the Windows app keeps it ("GrouPN" may change). Strings
/// that show it take it as their first format argument.
/// </summary>
public static class ProductInfo
{
    public const string Name = "GrouPN";

    /// <summary>The app's version, the agent's crates' own until releases stamp one.</summary>
    public const string Version = "0.3.2";

    /// <summary>Fills a product string, such as <see cref="Strings.Open"/>.</summary>
    public static string Fill(string format) =>
        string.Format(CultureInfo.CurrentCulture, format, Name);
}

/// <summary>Product strings filled once, for XAML to bind to.</summary>
public static class ProductText
{
    public static string Open => ProductInfo.Fill(Strings.Open);

    public static string Quit => ProductInfo.Fill(Strings.Quit);

    public static string Starting => ProductInfo.Fill(Strings.Starting);

    public static string KeepsTrying => ProductInfo.Fill(Strings.KeepsTrying);

    public static string UnreachableTitle => ProductInfo.Fill(Strings.UnreachableTitle);

    public static string UnreachableBody => ProductInfo.Fill(Strings.UnreachableBody);

    public static string FirstRunTitle => ProductInfo.Fill(Strings.FirstRunTitle);

    public static string KeysNotice => ProductInfo.Fill(Strings.KeysNotice);

    public static string HubNameHint => ProductInfo.Fill(Strings.HubNameHint);

    public static string BundleFileType => ProductInfo.Fill(Strings.BundleFileType);

    public static string ServiceReconnecting => ProductInfo.Fill(Strings.ServiceReconnecting);

    public static string CrashLoop => ProductInfo.Fill(Strings.CrashLoop);

    public static string LocalNetworkNeedsNewerService =>
        ProductInfo.Fill(Strings.LocalNetworkNeedsNewerService);

    public static string UpdatesNote => ProductInfo.Fill(Strings.UpdatesNote);

    public static string UpdatesNeedNewerService =>
        ProductInfo.Fill(Strings.UpdatesNeedNewerService);
}
