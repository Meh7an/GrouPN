using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Lan;

/// <summary>What the Peers and Services views show instead of, or with, their lists.</summary>
public enum LanState
{
    /// <summary>Off, connecting, reconnecting or down: the lists need the tunnel up.</summary>
    NotConnected,
    /// <summary>The Internet profile has no LAN: "LAN features are off".</summary>
    InternetProfile,
    /// <summary>The first read since connecting is in flight.</summary>
    Loading,
    /// <summary>The lists from the last read that worked.</summary>
    Ready,
    /// <summary>No read worked since connecting; the error says why.</summary>
    Failed,
}

/// <summary>What the server's last check of a service found.</summary>
public enum ReachabilityKind
{
    NotChecked,
    Checking,
    Reachable,
    Unreachable,
}

/// <summary>A service row's one button.</summary>
public enum ServiceAction
{
    /// <summary>Copies "address:port".</summary>
    Copy,
    /// <summary>Opens a web service in the browser.</summary>
    Open,
    /// <summary>Reads the lists again for a service the last check did not reach.</summary>
    CheckAgain,
    /// <summary>
    /// No button: from the saved list, a service not reachable now, or one whose peer's address
    /// is not known.
    /// </summary>
    None,
}

/// <summary>One row of the peers list.</summary>
/// <param name="Line">
/// "Node · Online · Local network · 1 subnet · 2 services", which wraps between its parts only.
/// </param>
/// <param name="AccessibleName">The row as a screen reader says it.</param>
public sealed record PeerRow(
    string Name,
    string Address,
    bool IsOnline,
    string Line,
    string AccessibleName);

/// <summary>One announced service, in the Services view or on a peer's page.</summary>
/// <param name="Detail">"TCP 445 · Reachable".</param>
/// <param name="Note">"No answer at 09:02" for a service the last check did not reach.</param>
/// <param name="Endpoint">"10.66.0.24:445", what Copy puts on the clipboard.</param>
/// <param name="Link">The browser link for a web service; null otherwise.</param>
/// <param name="AccessLine">"Access: follows the profile", "· set by you" for an override.</param>
/// <param name="LevelIndex">The level menu's checked choice, as <see cref="LevelText"/>'s.</param>
/// <param name="DefaultChoice">The menu's first choice: the peer's level, named.</param>
/// <param name="IsKept">From the saved list: reachable now by its level.</param>
/// <param name="IsForHub">This device's own level is for the selected hub alone.</param>
/// <param name="Hub">The selected hub's name where there are several; null with one.</param>
public sealed record ServiceRow(
    string Peer,
    string Name,
    string Detail,
    string? Note,
    ReachabilityKind Reach,
    ServiceAction Action,
    string ActionLabel,
    string ActionName,
    string Endpoint,
    Uri? Link,
    string AccessibleName,
    Transport Transport = Transport.Tcp,
    uint Port = 0,
    string AccessLine = "",
    int LevelIndex = LevelText.DefaultIndex,
    string DefaultChoice = "",
    bool IsKept = false,
    bool IsForHub = false,
    string? Hub = null)
{
    /// <summary>The level menu offers a level for the selected hub alone.</summary>
    public bool HasHubChoice => Hub is not null;

    /// <summary>The peer's own choice holds for every hub, so there is no level to narrow.</summary>
    public bool CanSetHubOnly => HasHubChoice && LevelIndex != LevelText.DefaultIndex;

    /// <summary>"Only while home is selected".</summary>
    public string HubOnlyLabel => Names.Format(Strings.LevelOnlyWhileSelected, Hub ?? "");

    public bool HasNote => Note is not null;

    public bool CanOpen => Link is not null;

    public bool HasAction => Action != ServiceAction.None;

    public string CopyLabel => Names.Format(Strings.CopyEndpoint, Endpoint);

    /// <summary>The row's More button: "More for Remote desktop".</summary>
    public string MoreName => Names.Format(Strings.ServiceMore, Name);

    /// <summary>The level menu's radio group, one per service across every menu.</summary>
    public string LevelGroup => $"level:{Peer}/{Transport}/{Port}";
}

/// <summary>A peer's services under its heading, "nas-04 · 10.66.0.24".</summary>
public sealed record ServiceGroup(string Heading, IReadOnlyList<ServiceRow> Rows);
