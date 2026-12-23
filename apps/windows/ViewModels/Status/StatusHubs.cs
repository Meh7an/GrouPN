using GrouPN.Agent.V1;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Status;

/// <summary>
/// A hub in the tray's Hubs submenu: a dot while selected, a check while it is not off.
/// </summary>
public sealed record TrayHub(string Id, string Name, bool IsSelected, bool IsOn);

/// <summary>
/// The hubs as Status and the tray name them. With one hub there is nothing to name, so every
/// member is empty and the texts stay as they are without hubs.
/// </summary>
/// <param name="maxNameLength">How long a name may be, for the tooltip; the rest is cut.</param>
internal sealed class StatusHubs(
    IReadOnlyCollection<ProfileStatus> hubs,
    int maxNameLength = HubText.MaxNameLength)
{
    private readonly IReadOnlyList<ProfileStatus> _hubs =
        hubs.Count > 1 ? HubText.InOrder(hubs) : [];

    public bool AreSeveral => _hubs.Count > 0;

    public int Count => _hubs.Count;

    public int Connected => HubText.ConnectedCount(_hubs);

    public bool IsAnyOn => _hubs.Any(hub => HubText.StateOf(hub) != HubState.Off);

    /// <summary>The selected hub's name; null with one hub.</summary>
    public string? Selected =>
        _hubs.FirstOrDefault(hub => hub.Selected) is { } hub ? NameOf(hub) : null;

    /// <summary>The names of the hubs besides the selected one in a state, by slot.</summary>
    public IReadOnlyList<string> Others(HubState state) =>
        [.. _hubs.Where(hub => !hub.Selected && HubText.StateOf(hub) == state).Select(NameOf)];

    public IReadOnlyList<TrayHub> Tray() =>
    [
        .. _hubs.Select(hub => new TrayHub(
            hub.Id,
            hub.Name,
            hub.Selected,
            HubText.StateOf(hub) != HubState.Off)),
    ];

    /// <summary>"office stays connected", "office and lab stay connected".</summary>
    public static string StayConnected(IReadOnlyList<string> names) =>
        Names.Format(
            names.Count == 1 ? Strings.HubStaysConnected : Strings.HubsStayConnected,
            Names.Join(names));

    /// <summary>"office can't be reached", "office and lab can't be reached".</summary>
    public static string CantBeReached(IReadOnlyList<string> names) =>
        Names.Format(Strings.HubUnreachable, Names.Join(names));

    private string NameOf(ProfileStatus hub) =>
        hub.Name.Length <= maxNameLength ? hub.Name : hub.Name[..(maxNameLength - 1)] + "…";
}
