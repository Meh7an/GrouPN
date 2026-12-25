using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Settings;

/// <summary>
/// A line under the local network switch: traffic goes on through the hub, so it is
/// information, not a fault.
/// </summary>
public sealed record LocalNetworkNote(string Title, string Body)
{
    /// <summary>The line as a screen reader says it.</summary>
    public string AccessibleName => $"{Title}. {Body}";
}

/// <summary>
/// Settings' Local network group (design/screens/ScreenLocalSetting.dc.html): the switch that
/// lets this device and others on one LAN reach each other without the hub, and why it is not
/// used where it is on. It follows the status stream. An agent before revision 26 has no switch
/// for it, so the group then says a newer service is needed.
/// </summary>
public sealed partial class LocalNetworkViewModel(IAgentGateway gateway) : ObservableObject
{
    private IReadOnlyList<ProfileStatus> _hubs = [];
    private bool _agentHasItOn;

    /// <summary>The agent has said how the switch stands.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanToggle))]
    public partial bool IsLoaded { get; private set; }

    /// <summary>The agent is older than revision 26.</summary>
    [ObservableProperty]
    public partial bool NeedsNewerService { get; private set; }

    /// <summary>"Use the local network between devices".</summary>
    [ObservableProperty]
    public partial bool IsOn { get; private set; }

    /// <summary>A change of the switch is on its way to the agent.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanToggle))]
    public partial bool IsSaving { get; private set; }

    public bool CanToggle => IsLoaded && !IsSaving;

    /// <summary>The switch's text, with the pause that turning it off can cause while on.</summary>
    [ObservableProperty]
    public partial string Note { get; private set; } = Strings.LocalNetworkNote;

    /// <summary>
    /// Why the local network is not used although it is on: what stops this device, once, then
    /// each hub that does not take part.
    /// </summary>
    [ObservableProperty]
    public partial IReadOnlyList<LocalNetworkNote> Notes { get; private set; } = [];

    /// <summary>The switch's text and the lines under it, as its description.</summary>
    [ObservableProperty]
    public partial string Description { get; private set; } = "";

    /// <summary>Why the last change failed; null when it did not.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        _hubs = [.. status.Profiles.OrderBy(hub => hub.Slot)];
        _agentHasItOn = status.HasLanDirect && status.LanDirect;
        IsLoaded = status.HasLanDirect;
        NeedsNewerService = !status.HasLanDirect;
        // A status during a change of the switch would undo it on screen until the change lands.
        if (!IsSaving)
        {
            IsOn = _agentHasItOn;
        }
        Render();
    }

    /// <summary>The page closed: what went wrong is not said again when it opens.</summary>
    public void Close() => Error = null;

    /// <summary>The switch moved: the agent lets the devices use the local network, or not.</summary>
    public async Task SetAsync(bool on)
    {
        if (on == IsOn || !CanToggle)
        {
            return;
        }
        IsSaving = true;
        IsOn = on;
        Error = null;
        Render();
        try
        {
            var response = await gateway.SetLanDirectAsync(on, CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
            }
            else
            {
                _agentHasItOn = on;
            }
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            IsSaving = false;
            IsOn = _agentHasItOn;
            Render();
        }
    }

    private void Render()
    {
        Note = IsOn
            ? $"{Strings.LocalNetworkNote} {Strings.LocalNetworkPause}"
            : Strings.LocalNetworkNote;
        var notes = IsOn ? NotesOf(_hubs) : [];
        if (!notes.SequenceEqual(Notes))
        {
            Notes = notes;
        }
        Description = string.Join(' ', Notes.Select(note => note.AccessibleName).Prepend(Note));
    }

    private static List<LocalNetworkNote> NotesOf(IReadOnlyList<ProfileStatus> hubs)
    {
        var notes = new List<LocalNetworkNote>();
        if (hubs.FirstOrDefault(hub => hub.LanDirect?.HasProblem == true) is { } blocked)
        {
            notes.Add(new(Strings.LocalNetworkBlocked, blocked.LanDirect.Problem));
        }
        foreach (var hub in hubs)
        {
            switch (hub.LanDirect?.Offer)
            {
                case LanDirectOffer.TurnedOff:
                    notes.Add(new(
                        Names.Format(Strings.HubLocalNetworkOff, hub.Name),
                        Names.Format(Strings.HubLocalNetworkOffBody, hub.Name)));
                    break;
                case LanDirectOffer.TooOld:
                    notes.Add(new(
                        Names.Format(Strings.HubTooOld, hub.Name),
                        Names.Format(Strings.HubTooOldBody, hub.Name)));
                    break;
            }
        }
        return notes;
    }
}
