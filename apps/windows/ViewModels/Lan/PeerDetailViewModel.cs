using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Lan;

/// <summary>
/// A peer's page: its presence, addresses, published subnets and services. It follows each new
/// read of the lists until it is closed.
/// </summary>
public sealed partial class PeerDetailViewModel : ObservableObject
{
    private readonly EventHandler _onSnapshot;

    /// <summary>
    /// Where each hub lists the device. Its first address can change, so it is known by all.
    /// </summary>
    private IReadOnlyList<DeviceKey> _keys;

    internal PeerDetailViewModel(LanViewModel lan, PeerRow row)
    {
        Lan = lan;
        Name = row.Name;
        _keys = [row.Key];
        _onSnapshot = (_, _) => Render();
        Lan.SnapshotChanged += _onSnapshot;
        Render();
    }

    /// <summary>The shared lists and their copy and open commands, for the page to bind.</summary>
    public LanViewModel Lan { get; }

    [ObservableProperty]
    public partial string Name { get; private set; }

    /// <summary>
    /// "Node · Online · seen 48 s ago"; without the time where each address has its own state.
    /// </summary>
    [ObservableProperty]
    public partial string Subtitle { get; private set; } = "";

    [ObservableProperty]
    public partial string Address { get; private set; } = "";

    /// <summary>
    /// "Local network, encrypted" or "Through home"; empty where no hub is named, and for a peer
    /// whose hub does not answer.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasPath))]
    public partial string Path { get; private set; } = "";

    public bool HasPath => Path.Length > 0;

    /// <summary>
    /// An entry per address where several hubs list peers, in place of <see cref="Address"/> and
    /// <see cref="Path"/>.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasEntries), nameof(IsSubnetsSectionVisible))]
    public partial IReadOnlyList<AddressEntry> Entries { get; private set; } = [];

    public bool HasEntries => Entries.Count > 0;

    /// <summary>The names that lead to the device; empty while none does.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNames))]
    public partial IReadOnlyList<PeerNameRow> PeerNames { get; private set; } = [];

    public bool HasNames => PeerNames.Count > 0;

    /// <summary>What the names are for and, with several addresses, where they lead.</summary>
    [ObservableProperty]
    public partial string NamesIntro { get; private set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsSubnetsSectionVisible))]
    public partial IReadOnlyList<SubnetGroup> Subnets { get; private set; } = [];

    /// <summary>With one hub the subnets have a section; else they stand under the entries.</summary>
    public bool IsSubnetsSectionVisible => Subnets.Count > 0 && !HasEntries;

    /// <summary>"Services", or "Services on home" where several hubs list peers.</summary>
    [ObservableProperty]
    public partial string ServicesTitle { get; private set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasServices))]
    public partial IReadOnlyList<ServiceRow> Services { get; private set; } = [];

    public bool HasServices => Services.Count > 0;

    /// <summary>
    /// The services section shows; for a phone, only with GrouPN's app and a service announced.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsServicesTitleVisible))]
    public partial bool IsServicesVisible { get; private set; }

    [ObservableProperty]
    public partial bool IsNoServicesVisible { get; private set; }

    [ObservableProperty]
    public partial string NoServicesText { get; private set; } = "";

    /// <summary>
    /// "Services show for the selected hub, home.", for a device that is not on it; else empty.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasServicesNote), nameof(IsServicesTitleVisible))]
    public partial string ServicesNote { get; private set; } = "";

    public bool HasServicesNote => ServicesNote.Length > 0;

    public bool IsServicesTitleVisible => IsServicesVisible || HasServicesNote;

    /// <summary>A phone with the sing-box app gets a note about it.</summary>
    [ObservableProperty]
    public partial bool IsPhoneNoteVisible { get; private set; }

    /// <summary>The latest read no longer lists the peer.</summary>
    [ObservableProperty]
    public partial bool IsGone { get; private set; }

    [ObservableProperty]
    public partial string GoneText { get; private set; } = "";

    /// <summary>Stops following the lists; the page was left.</summary>
    internal void Close() => Lan.SnapshotChanged -= _onSnapshot;

    private void Render()
    {
        var shown = Lan.Shown;
        if (shown?.Find(_keys) is not { } device)
        {
            // Without a read (not connected), the page shows the LAN's own message instead.
            IsGone = shown is not null;
            GoneText = Names.Format(
                Lan.HasHubName ? Strings.PeerGoneOrHub : Strings.PeerGone, Name);
            return;
        }
        var keys = Devices.KeysOf(device);
        // A hub that lists it no more keeps its place, since that hub may only be off for now.
        _keys = [.. keys, .. _keys.Where(key => keys.All(now => now.Hub != key.Hub))];
        var page = shown.Page(device);
        IsGone = false;
        Name = device.Name;
        Subtitle = page.Subtitle;
        Address = page.Address;
        Path = page.Path;
        // The same entries again would drop the focus of their Copy buttons.
        if (!Entries.SequenceEqual(page.Entries))
        {
            Entries = page.Entries;
        }
        if (!PeerNames.SequenceEqual(page.Names.Rows))
        {
            PeerNames = page.Names.Rows;
        }
        NamesIntro = page.Names.Intro;
        Subnets = page.Subnets;
        ServicesTitle = page.ServicesTitle;
        Services = page.Services;
        IsServicesVisible = page.IsServicesVisible;
        IsNoServicesVisible = page.IsServicesVisible && page.Services.Count == 0;
        NoServicesText = page.NoServicesText;
        ServicesNote = page.ServicesNote;
        IsPhoneNoteVisible = page.IsPhoneNoteVisible;
    }
}
