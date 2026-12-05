using System.Globalization;
using System.Net;
using System.Net.Sockets;
using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// Domain names and hosts as the agent parses them: a trailing dot dropped, lowercased, at most
/// 253 characters, labels of 1-63 letters, digits and inner hyphens, and a last label that is
/// not all digits. A host made only of digits and dots is an IPv4 address instead.
/// </summary>
public static class DomainNames
{
    private const int MaxLength = 253;
    private const int MaxLabelLength = 63;

    /// <summary>The name as the server keeps it; null when it is not a domain name.</summary>
    public static string? Normalize(string input)
    {
        var text = input.Trim();
        if (text.EndsWith('.'))
        {
            text = text[..^1];
        }
        text = text.ToLowerInvariant();
        if (text.Length is 0 or > MaxLength || !text.All(char.IsAscii))
        {
            return null;
        }
        var labels = text.Split('.');
        return labels.All(IsLabel) && !labels[^1].All(char.IsAsciiDigit) ? text : null;
    }

    /// <summary>An IPv4 address or a domain name, as a CDN edge; null when it is neither.</summary>
    public static string? NormalizeHost(string input)
    {
        var text = input.Trim();
        if (text.Length > 0 && text.All(c => char.IsAsciiDigit(c) || c == '.'))
        {
            return IPAddress.TryParse(text, out var address)
                && address.AddressFamily == AddressFamily.InterNetwork
                && address.ToString() == text
                    ? text
                    : null;
        }
        return Normalize(text);
    }

    private static bool IsLabel(string label) =>
        label.Length is >= 1 and <= MaxLabelLength
        && label.All(c => char.IsAsciiLetterLower(c) || char.IsAsciiDigit(c) || c == '-')
        && !label.StartsWith('-')
        && !label.EndsWith('-');
}

/// <summary>The Change REALITY SNI dialog: one domain name, other than the current one.</summary>
public sealed partial class SniForm : ObservableObject
{
    private readonly string _current;

    public SniForm(string current)
    {
        _current = current;
    }

    /// <summary>"Now www.example.com."</summary>
    public string Now => Names.Format(Strings.AdminSniNow, _current);

    [ObservableProperty]
    public partial string Input { get; set; } = "";

    /// <summary>The name to send; null while the field is empty or not valid.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial string? Sni { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasInputError))]
    public partial string? InputError { get; private set; }

    public bool HasInputError => InputError is not null;

    /// <summary>The server's refusal, shown above the field.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave), nameof(CanEdit))]
    public partial bool IsBusy { get; set; }

    public bool CanEdit => !IsBusy;

    public bool CanSave => Sni is not null && !IsBusy;

    partial void OnInputChanged(string value)
    {
        var sni = DomainNames.Normalize(value);
        InputError = value.Trim().Length == 0 ? null
            : sni is null ? Strings.AdminDomainInvalid
            : sni == _current ? Strings.AdminSniSame
            : null;
        Sni = InputError is null ? sni : null;
    }
}

/// <summary>
/// The Turn on and Change dialogs of the CDN fallback: its proxied domain, the origin port
/// Cloudflare connects to, and an optional clean address for clients to dial. A running
/// fallback keeps its port; moving it means turning it off first.
/// </summary>
public sealed partial class CdnForm : ObservableObject
{
    /// <summary>Cloudflare's HTTPS ports other than 443, which REALITY holds.</summary>
    public static readonly IReadOnlyList<uint> Ports = [2053, 2083, 2087, 2096, 8443];

    private readonly CdnSettings? _current;

    public CdnForm(CdnSettings? current)
    {
        _current = current;
        if (current is not null)
        {
            Domain = current.Domain;
            Edge = current.Edge;
            var index = Ports.ToList().IndexOf(current.OriginPort);
            PortIndex = index < 0 ? 0 : index;
        }
    }

    public bool IsNew => _current is null;

    public string Title => IsNew ? Strings.AdminCdnOnTitle : Strings.AdminCdnChangeTitle;

    public string SaveLabel => IsNew ? Strings.AdminCdnOnButton : Strings.Save;

    /// <summary>The port picker's labels, in index order.</summary>
    public IReadOnlyList<string> PortNames { get; } =
        [.. Ports.Select(port => port.ToString(CultureInfo.CurrentCulture))];

    /// <summary>A running fallback keeps its port.</summary>
    public bool CanPickPort => IsNew && !IsBusy;

    public bool IsPortLocked => !IsNew;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial string Domain { get; set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasDomainError))]
    public partial string? DomainError { get; private set; }

    public bool HasDomainError => DomainError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial int PortIndex { get; set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial string Edge { get; set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasEdgeError))]
    public partial string? EdgeError { get; private set; }

    public bool HasEdgeError => EdgeError is not null;

    /// <summary>The server's refusal, shown above the fields.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave), nameof(CanPickPort), nameof(CanEdit))]
    public partial bool IsBusy { get; set; }

    public bool CanEdit => !IsBusy;

    public bool CanSave => !IsBusy && ToSettings() is { } settings && !settings.Equals(_current);

    partial void OnDomainChanged(string value) =>
        DomainError = value.Trim().Length > 0 && DomainNames.Normalize(value) is null
            ? Strings.AdminDomainInvalid
            : null;

    partial void OnEdgeChanged(string value) =>
        EdgeError = value.Trim().Length > 0 && DomainNames.NormalizeHost(value) is null
            ? Strings.AdminEdgeInvalid
            : null;

    /// <summary>The settings to send; null while a field is not valid.</summary>
    public CdnSettings? ToSettings()
    {
        if (DomainNames.Normalize(Domain) is not { } domain
            || PortIndex < 0
            || PortIndex >= Ports.Count)
        {
            return null;
        }
        var settings = new CdnSettings { Domain = domain, OriginPort = Ports[PortIndex] };
        if (Edge.Trim().Length > 0)
        {
            if (DomainNames.NormalizeHost(Edge) is not { } edge)
            {
                return null;
            }
            settings.Edge = edge;
        }
        return settings;
    }
}
