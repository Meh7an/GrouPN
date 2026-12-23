using System.Globalization;
using System.Net;
using System.Net.Sockets;
using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>
/// A host number field with the server's free numbers as suggestions. A number another peer
/// holds is not refused here: the server names that peer when it refuses it.
/// </summary>
public sealed partial class HostField : ObservableObject
{
    private readonly uint? _current;
    private IReadOnlyList<uint> _free = [];

    public HostField(string prefix, uint? current = null)
    {
        Prefix = prefix;
        _current = current;
    }

    /// <summary>"10.66.0.", shown before the field.</summary>
    public string Prefix { get; }

    [ObservableProperty]
    public partial string Input { get; set; } = "";

    /// <summary>The number to use; null while the field is empty or not valid.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsValid))]
    public partial uint? Host { get; private set; }

    /// <summary>Why the number cannot be used; null while it can or the field is empty.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError), nameof(IsValid))]
    public partial string? Error { get; set; }

    public bool HasError => Error is not null;

    public bool IsValid => Host is not null && Error is null;

    [ObservableProperty]
    public partial IReadOnlyList<string> Suggestions { get; private set; } = [];

    /// <summary>
    /// Takes the server's free numbers; with <paramref name="fillLowest"/>, an empty field gets
    /// the lowest one.
    /// </summary>
    public void SetFree(IReadOnlyList<uint> free, bool fillLowest)
    {
        _free = free;
        if (fillLowest && Input.Length == 0 && free.Count > 0)
        {
            Input = free.Min().ToString(CultureInfo.InvariantCulture);
        }
        Suggestions = HostNumbers.Suggest(_free, Input);
    }

    partial void OnInputChanged(string value)
    {
        Suggestions = HostNumbers.Suggest(_free, value);
        if (value.Trim().Length == 0)
        {
            Host = null;
            Error = null;
        }
        else if (!HostNumbers.TryParse(value, out var host))
        {
            Host = null;
            Error = Strings.AddressNotANumber;
        }
        else
        {
            Host = host;
            Error = host == _current ? Strings.AdminMoveSameAddress : null;
        }
    }
}

/// <summary>
/// The Add peer dialog: a name, a kind, an address from the free ones and, for a node, the real
/// subnets it routes. Everything the agent would refuse as malformed is checked here first.
/// </summary>
public sealed partial class AddPeerForm : ObservableObject
{
    private const int MaxNameLength = 63;
    private readonly IPNetwork _overlay;

    /// <param name="overlay">The network of the hub the peer joins.</param>
    public AddPeerForm(IPNetwork overlay)
    {
        _overlay = overlay;
        Host = new HostField(HostNumbers.Prefix(overlay));
        Host.PropertyChanged += (_, _) => OnPropertyChanged(nameof(CanAdd));
    }

    public HostField Host { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanAdd))]
    public partial string Name { get; set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNameError), nameof(ShowsNameHint), nameof(CanAdd))]
    public partial string? NameError { get; private set; }

    public bool HasNameError => NameError is not null;

    /// <summary>The name's hint shows until an error takes its place.</summary>
    public bool ShowsNameHint => NameError is null;

    /// <summary>0 for a node, 1 for a phone, as the dialog's radio buttons are ordered.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsNode), nameof(CanAdd))]
    public partial int KindIndex { get; set; }

    public bool IsNode => KindIndex == 0;

    public DeviceKind Kind => IsNode ? DeviceKind.Node : DeviceKind.App;

    /// <summary>A node's subnets, separated by commas or spaces: "192.168.50.0/24".</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanAdd))]
    public partial string Subnets { get; set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSubnetsError), nameof(CanAdd))]
    public partial string? SubnetsError { get; private set; }

    public bool HasSubnetsError => SubnetsError is not null;

    /// <summary>The server's refusal or a failed read of the free addresses.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanAdd), nameof(CanEdit))]
    public partial bool IsBusy { get; set; }

    public bool CanEdit => !IsBusy;

    public bool CanAdd =>
        !IsBusy
        && Name.Length > 0
        && NameError is null
        && Host.IsValid
        && SubnetsError is null;

    partial void OnNameChanged(string value) => NameError = CheckName(value);

    /// <summary>Shows the server's refusal of the name, such as another peer having it.</summary>
    public void ShowNameError(string? error) => NameError = error;

    partial void OnSubnetsChanged(string value) =>
        SubnetsError = IsNode ? CheckSubnets(SplitSubnets(value), _overlay) : null;

    partial void OnKindIndexChanged(int value) =>
        SubnetsError = IsNode ? CheckSubnets(SplitSubnets(Subnets), _overlay) : null;

    /// <summary>The peer to add; null while a field is not valid.</summary>
    public Peer? ToPeer()
    {
        if (!CanAdd || Host.Host is not { } host)
        {
            return null;
        }
        var peer = new Peer
        {
            Name = Name,
            Kind = Kind,
            Host = new OverlayHost { Number = host },
        };
        if (IsNode)
        {
            peer.Subnets.Add(SplitSubnets(Subnets));
        }
        return peer;
    }

    /// <summary>One DNS label: lowercase letters, digits and inner hyphens.</summary>
    public static string? CheckName(string name)
    {
        if (name.Length == 0)
        {
            return null;
        }
        var valid = name.Length <= MaxNameLength
            && name.All(c => char.IsAsciiLetterLower(c) || char.IsAsciiDigit(c) || c == '-')
            && !name.StartsWith('-')
            && !name.EndsWith('-');
        return valid ? null : Strings.AdminNameInvalid;
    }

    /// <summary>
    /// Each subnet is a network address with its prefix, outside <paramref name="overlay"/>,
    /// listed once.
    /// </summary>
    public static string? CheckSubnets(IReadOnlyList<string> subnets, IPNetwork overlay)
    {
        var seen = new List<IPNetwork>();
        foreach (var text in subnets)
        {
            if (!TryParseNetwork(text, out var network))
            {
                return Names.Format(Strings.AdminSubnetInvalid, text);
            }
            if (Overlaps(network, overlay))
            {
                return Names.Format(Strings.AdminSubnetInOverlay, text);
            }
            if (seen.Contains(network))
            {
                return Names.Format(Strings.AdminSubnetTwice, text);
            }
            seen.Add(network);
        }
        return null;
    }

    public static List<string> SplitSubnets(string text) =>
        [.. text.Split([',', ' ', ';'], StringSplitOptions.RemoveEmptyEntries)];

    private static bool TryParseNetwork(string text, out IPNetwork network)
    {
        network = default;
        var slash = text.IndexOf('/');
        if (slash < 0
            || !IPAddress.TryParse(text[..slash], out var address)
            || address.AddressFamily != AddressFamily.InterNetwork
            || address.ToString() != text[..slash])
        {
            return false;
        }
        var prefix = text[(slash + 1)..];
        // IPNetwork.TryParse takes an address with host bits set; the server does not.
        return prefix.Length is >= 1 and <= 2
            && prefix.All(char.IsAsciiDigit)
            && !(prefix.Length == 2 && prefix[0] == '0')
            && IPNetwork.TryParse(text, out network)
            && network.BaseAddress.Equals(address);
    }

    private static bool Overlaps(IPNetwork a, IPNetwork b) =>
        a.Contains(b.BaseAddress) || b.Contains(a.BaseAddress);
}
