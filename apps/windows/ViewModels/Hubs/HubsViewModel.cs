using System.Collections.ObjectModel;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Hubs;

/// <summary>
/// The Hubs page (design/screens/ScreenHubs.dc.html): every hub this device has joined, with its
/// state, select, connect, disconnect, rename and remove. One change goes to the agent at a
/// time, by the hub's id, which a rename keeps; nothing moves ahead of the agent's status.
/// </summary>
public sealed partial class HubsViewModel : ObservableObject
{
    private readonly IAgentGateway _gateway;
    private readonly IClipboard _clipboard;
    private IReadOnlyDictionary<string, int> _ruleUses = new Dictionary<string, int>();
    private bool _known;
    private bool _reachable;
    private bool _busy;
    private (string Hub, string Text, bool IsConflict)? _failure;
    private string? _dialogHub;

    public HubsViewModel(IAgentGateway gateway, IClipboard clipboard)
    {
        _gateway = gateway;
        _clipboard = clipboard;
    }

    /// <summary>The hubs by slot, one row each.</summary>
    public ObservableCollection<HubRow> Rows { get; } = [];

    /// <summary>The hubs as the last status had them, by slot.</summary>
    public IReadOnlyList<ProfileStatus> All { get; private set; } = [];

    /// <summary>How many hubs the device can hold; 0 when the agent does not say.</summary>
    public uint Max { get; private set; }

    public ProfileStatus? Selected => All.FirstOrDefault(hub => hub.Selected);

    /// <summary>"2 of 3 connected · 1 can't be reached".</summary>
    [ObservableProperty]
    public partial string Summary { get; private set; } = "";

    /// <summary>Why Add hub is off: the device holds as many hubs as it can.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasLimitNote))]
    public partial string? LimitNote { get; private set; }

    public bool HasLimitNote => LimitNote is not null;

    [ObservableProperty]
    public partial bool CanAdd { get; private set; }

    /// <summary>Whether a row's button or menu, or the tray's Hubs submenu, can act now.</summary>
    [ObservableProperty]
    public partial bool CanAct { get; private set; }

    /// <summary>
    /// A sentence for a screen reader: a hub that is not selected changed its state. Status's
    /// title speaks for the selected hub.
    /// </summary>
    public event EventHandler<string>? Announced;

    /// <summary>
    /// A change ended: the reason it was refused, which the hub's row shows too, or null.
    /// </summary>
    public event EventHandler<string?>? Finished;

    /// <summary>The open dialog's hub is gone, or the agent is away: the dialog closes.</summary>
    public event EventHandler? DialogsClosed;

    /// <summary>Takes the hubs of a status.</summary>
    public void Apply(AgentStatus status)
    {
        var before = All.ToDictionary(hub => hub.Id, HubText.StateOf);
        All = HubText.InOrder(status.Profiles);
        Max = status.MaxProfiles;
        _reachable = true;
        if (_failure is { } failure && !IsHere(failure.Hub))
        {
            _failure = null;
        }
        if (_dialogHub is { } open && !IsHere(open))
        {
            CloseDialogs();
        }
        Render();
        if (_known)
        {
            foreach (var hub in All.Where(hub => !hub.Selected))
            {
                var now = HubText.StateOf(hub);
                if (before.TryGetValue(hub.Id, out var was) && was != now)
                {
                    Announced?.Invoke(this, HubText.Announcement(now, hub.Name));
                }
            }
        }
        _known = true;
    }

    /// <summary>
    /// The stream ended and the app is asking again: the hubs stay, with every action off.
    /// </summary>
    public void SetServiceReconnecting()
    {
        _reachable = false;
        Render();
    }

    /// <summary>The agent is away: the next status is news to nobody.</summary>
    public void SetUnreachable()
    {
        _reachable = false;
        _known = false;
        _failure = null;
        CloseDialogs();
        Render();
    }

    /// <summary>How many rules name each hub, by the hub's id.</summary>
    public void SetRuleUses(IReadOnlyDictionary<string, int> uses)
    {
        _ruleUses = uses;
        Render();
    }

    /// <summary>
    /// Makes a hub the selected one. The radio buttons go back at once: the agent's status moves
    /// the mark once the hub is the selected one.
    /// </summary>
    public Task SelectAsync(string id)
    {
        foreach (var row in Rows)
        {
            row.ShowSelectionAgain();
        }
        return Find(id) is { Selected: false } && CanAct
            ? RunAsync(id, async () =>
                (await _gateway.SelectProfileAsync(id, CancellationToken.None)).Error)
            : Task.CompletedTask;
    }

    /// <summary>A row's button: connect, disconnect, or stop a connect in progress.</summary>
    [RelayCommand]
    private Task ActAsync(HubRow row) =>
        row.HasAction ? SetConnectedAsync(row.Id, row.Action == HubAction.Connect) : Task.CompletedTask;

    /// <summary>Connects or disconnects a hub; one that is there already sends nothing.</summary>
    public Task SetConnectedAsync(string id, bool connected)
    {
        if (!CanAct
            || Find(id) is not { } hub
            || connected != (HubText.StateOf(hub) == HubState.Off))
        {
            return Task.CompletedTask;
        }
        return connected
            ? ConnectAddedAsync(id)
            : RunAsync(id, async () =>
                (await _gateway.DisconnectProfileAsync(id, CancellationToken.None)).Error);
    }

    /// <summary>Connects a hub just added, which a status may not list yet.</summary>
    public Task ConnectAddedAsync(string id) =>
        CanAct
            ? RunAsync(id, async () =>
                (await _gateway.ConnectProfileAsync(id, CancellationToken.None)).Error)
            : Task.CompletedTask;

    [RelayCommand]
    private void CopyAddress(HubRow row) => _clipboard.SetText(row.Address);

    /// <summary>The Rename dialog; null while no change can start or the hub is gone.</summary>
    public HubRename? CreateRename(HubRow row)
    {
        if (!CanAct || Find(row.Id) is not { } hub)
        {
            return null;
        }
        _dialogHub = hub.Id;
        return new HubRename(hub.Id, hub.Name);
    }

    /// <summary>
    /// Sends the dialog's name. Returns true once the agent took it; otherwise the dialog shows
    /// why and stays open.
    /// </summary>
    public async Task<bool> SaveRenameAsync(HubRename rename)
    {
        if (!rename.CanSave || !CanAct)
        {
            return false;
        }
        rename.IsSaving = true;
        var refusal = await SendAsync(async () => (await _gateway.RenameProfileAsync(
            rename.Id,
            rename.Input.Trim(),
            CancellationToken.None)).Error);
        rename.IsSaving = false;
        if (refusal is { } refused)
        {
            rename.Refuse(refused.Text);
        }
        return refusal is null;
    }

    /// <summary>
    /// The question before a hub is removed; null for the selected hub, which another one takes
    /// over from first.
    /// </summary>
    public HubRemoval? CreateRemoval(HubRow row)
    {
        if (!CanAct || Find(row.Id) is not { Selected: false } hub)
        {
            return null;
        }
        _dialogHub = hub.Id;
        var used = Uses(hub.Id);
        var rules = used switch
        {
            0 => null,
            1 => Names.Format(Strings.RemoveHubRulesOne, hub.Name),
            _ => Names.Format(Strings.RemoveHubRulesMany, hub.Name, used),
        };
        return new HubRemoval(hub.Id, hub.Name, rules);
    }

    /// <summary>Removes the hub whose question was answered with yes.</summary>
    public Task RemoveAsync(HubRemoval removal) =>
        CanAct && Find(removal.Id) is { Selected: false }
            ? RunAsync(removal.Id, async () =>
                (await _gateway.RemoveProfileAsync(removal.Id, CancellationToken.None)).Error)
            : Task.CompletedTask;

    /// <summary>The dialog of a hub closed.</summary>
    public void DialogClosed() => _dialogHub = null;

    private void CloseDialogs()
    {
        if (_dialogHub is not null)
        {
            _dialogHub = null;
            DialogsClosed?.Invoke(this, EventArgs.Empty);
        }
    }

    private ProfileStatus? Find(string id) => All.FirstOrDefault(hub => hub.Id == id);

    private bool IsHere(string id) => Find(id) is not null;

    private int Uses(string id) => _ruleUses.GetValueOrDefault(id);

    /// <summary>Sends one change and keeps its refusal for the hub's row.</summary>
    private async Task RunAsync(string id, Func<Task<Error?>> call)
    {
        string? reason = null;
        if (await SendAsync(call) is { } refused)
        {
            _failure = (id, refused.Text, refused.IsConflict);
            Render();
            reason = Find(id) is { } hub ? ErrorOf(hub) ?? refused.Text : refused.Text;
        }
        Finished?.Invoke(this, reason);
    }

    /// <summary>Sends one change; returns why it was refused, or null once it was made.</summary>
    private async Task<(string Text, bool IsConflict)?> SendAsync(Func<Task<Error?>> call)
    {
        _failure = null;
        _busy = true;
        Render();
        try
        {
            return await call() is { } error
                ? (Names.For(error),
                    error.Agent?.KindCase == AgentError.KindOneofCase.ProfileConflict)
                : null;
        }
        catch (AgentException)
        {
            return (ProductInfo.Fill(Strings.ErrorUnavailable), false);
        }
        finally
        {
            _busy = false;
            Render();
        }
    }

    private void Render()
    {
        var connected = Names.Format(
            Strings.HubsConnected,
            HubText.ConnectedCount(All),
            All.Count);
        var unreachable = All.Count(hub => HubText.StateOf(hub) == HubState.Unreachable);
        Summary = unreachable == 0
            ? connected
            : string.Join(
                Strings.LineSeparator,
                connected,
                Names.Format(Strings.HubsUnreachable, unreachable));
        var isFull = Max > 0 && All.Count >= Max;
        LimitNote = isFull ? Names.Format(Strings.HubLimit, Max) : null;
        CanAdd = _reachable && !isFull;
        CanAct = _reachable && !_busy;

        for (var index = 0; index < All.Count; index++)
        {
            Fill(RowAt(index, All[index].Id), All[index]);
        }
        while (Rows.Count > All.Count)
        {
            Rows.RemoveAt(Rows.Count - 1);
        }
    }

    /// <summary>The hub's own row at its place, moved there or made for it.</summary>
    private HubRow RowAt(int index, string id)
    {
        // The rows before the place are the hubs before it, so any other row here is a hub that
        // is gone or one that comes later.
        while (index < Rows.Count && Rows[index].Id != id)
        {
            if (Rows.Skip(index).Any(row => row.Id == id))
            {
                Rows.RemoveAt(index);
            }
            else
            {
                Rows.Insert(index, new HubRow(id));
            }
        }
        if (index == Rows.Count)
        {
            Rows.Add(new HubRow(id));
        }
        return Rows[index];
    }

    private void Fill(HubRow row, ProfileStatus hub)
    {
        var state = HubText.StateOf(hub);
        var used = Uses(hub.Id);
        var exitIsDown = hub.HasExitUp && !hub.ExitUp;
        var after = state switch
        {
            _ when hub.Selected => Strings.HubSelected,
            HubState.Connected => Strings.HubLanOnly,
            HubState.Off when exitIsDown || used == 0 => null,
            HubState.Off => used == 1
                ? Strings.HubUsedByOne
                : Names.Format(Strings.HubUsedByMany, used),
            _ => null,
        };
        row.Name = hub.Name;
        row.Address = hub.Address;
        row.IsSelected = hub.Selected;
        row.State = state;
        row.StateLine = after is null
            ? HubText.Word(state)
            : string.Join(Strings.LineSeparator, HubText.Word(state), after);
        row.Action = state switch
        {
            HubState.Off => HubAction.Connect,
            _ when hub.Selected => HubAction.None,
            HubState.Connecting => HubAction.Cancel,
            _ => HubAction.Disconnect,
        };
        var error = ErrorOf(hub);
        // An off hub that a rule names has its exit tried all the same.
        var keepsTrying = state == HubState.Unreachable
            || (state == HubState.Off && !hub.Selected && used > 0 && exitIsDown);
        row.IsNoteError = error is not null;
        row.Note = error ?? (keepsTrying ? KeepsTrying(hub, used) : null);
    }

    private static string KeepsTrying(ProfileStatus hub, int used) =>
        used == 0 || hub.Selected
            ? ProductText.KeepsTrying
            : used == 1
                ? Names.Format(Strings.HubKeepsTryingOne, ProductInfo.Name, hub.Name)
                : Names.Format(Strings.HubKeepsTryingMany, ProductInfo.Name, hub.Name, used);

    /// <summary>
    /// Why the last change to <paramref name="hub"/> failed, or why the agent keeps it off. Two
    /// hubs on one network read the same either way, and only while the other is in the way.
    /// </summary>
    private string? ErrorOf(ProfileStatus hub)
    {
        var failure = _failure is { } last && last.Hub == hub.Id ? last : default;
        if (HubText.StateOf(hub) == HubState.Off
            && (failure.IsConflict || hub.HasRefused)
            && InTheWayOf(hub) is { } other)
        {
            return Names.Format(Strings.HubOverlap, hub.Name, other.Name, hub.Overlay);
        }
        if (failure.IsConflict)
        {
            return null;
        }
        return failure.Text ?? (hub.HasRefused ? hub.Refused : null);
    }

    /// <summary>A hub that is up on the network <paramref name="hub"/> needs.</summary>
    private ProfileStatus? InTheWayOf(ProfileStatus hub) =>
        All.FirstOrDefault(other => other.Id != hub.Id
            && HubText.StateOf(other) != HubState.Off
            && HubText.Overlap(other.Overlay, hub.Overlay));
}
