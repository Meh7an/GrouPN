using System.Globalization;
using System.Net;

namespace GrouPN.ViewModels;

/// <summary>
/// Host numbers on a hub's network, such as 10.66.0.2 to 10.66.0.254, as the address fields take
/// them.
/// </summary>
public static class HostNumbers
{
    /// <summary>How many free numbers a field suggests at once.</summary>
    public const int MaxSuggestions = 8;

    public const uint Min = 2;
    public const uint Max = 254;

    /// <summary>
    /// What an address on a hub's /24 network starts with: "10.66.0." for 10.66.0.0/24.
    /// </summary>
    public static string Prefix(IPNetwork overlay)
    {
        var address = overlay.BaseAddress.ToString();
        return address[..(address.LastIndexOf('.') + 1)];
    }

    /// <summary>Reads a typed number: digits, <see cref="Min"/> to <see cref="Max"/>.</summary>
    public static bool TryParse(string text, out uint host)
    {
        host = 0;
        var trimmed = text.Trim();
        return trimmed.Length > 0
            && trimmed.All(char.IsAsciiDigit)
            && uint.TryParse(trimmed, CultureInfo.InvariantCulture, out host)
            && host is >= Min and <= Max;
    }

    /// <summary>Free numbers that start with what is typed, in the order given.</summary>
    public static List<string> Suggest(IEnumerable<uint> free, string text)
    {
        var typed = text.Trim();
        return [.. free
            .Select(host => host.ToString(CultureInfo.InvariantCulture))
            .Where(host => host.StartsWith(typed, StringComparison.Ordinal) && host != typed)
            .Take(MaxSuggestions)];
    }
}
