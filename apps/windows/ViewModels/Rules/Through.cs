using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Hubs;

namespace GrouPN.ViewModels.Rules;

/// <summary>
/// The Through field of the rule forms: the hub an always rule goes through. A hub the rule
/// names that is gone stays an option, so that opening the form changes nothing.
/// </summary>
public sealed partial class Through : ObservableObject
{
    private readonly List<(string? Hub, string? Note)> _options = [];
    private readonly int _first;

    private Through(IReadOnlyList<ProfileStatus> hubs, string? via)
    {
        var labels = new List<string>();
        void Add(string? hub, string label, string? note)
        {
            _options.Add((hub, note));
            labels.Add(label);
        }
        var selected = hubs.FirstOrDefault(hub => hub.Selected)?.Name ?? "";
        Add(null, Names.Format(Strings.ThroughSelected, selected), null);
        foreach (var hub in hubs)
        {
            var isOff = HubText.StateOf(hub) == HubState.Off;
            Add(
                hub.Id,
                isOff ? Names.Format(Strings.ThroughOff, hub.Name) : hub.Name,
                Names.Format(
                    isOff ? Strings.ThroughNoteOff : Strings.ThroughNote,
                    hub.Name,
                    ProductInfo.Name));
        }
        if (via is not null && hubs.All(hub => hub.Id != via))
        {
            Add(via, Strings.ThroughRemoved, Strings.ThroughNoteRemoved);
        }
        Labels = labels;
        _first = Math.Max(0, _options.FindIndex(option => option.Hub == via));
        ChosenIndex = _first;
    }

    /// <summary>
    /// The field for a rule that names <paramref name="via"/>, on a device with
    /// <paramref name="hubs"/>; null where there is nothing to pick: one hub, and a rule that
    /// names none.
    /// </summary>
    internal static Through? For(IReadOnlyList<ProfileStatus> hubs, string? via) =>
        hubs.Count < 2 && via is null ? null : new Through(hubs, via);

    /// <summary>The options: "Selected hub (home now)", "home", "office", "lab (off)".</summary>
    public IReadOnlyList<string> Labels { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(Note), nameof(HasNote))]
    public partial int ChosenIndex { get; set; }

    /// <summary>What the pick means when its hub is off or stops answering.</summary>
    public string? Note => IsAnOption ? _options[ChosenIndex].Note : null;

    public bool HasNote => Note is not null;

    /// <summary>
    /// What the change sends: the hub's id, an empty text for the selected hub, or null to leave
    /// the rule's hub as it is.
    /// </summary>
    internal string? Value =>
        IsAnOption && ChosenIndex != _first ? _options[ChosenIndex].Hub ?? "" : null;

    /// <summary>A list control has no choice for a moment while its items change.</summary>
    private bool IsAnOption => ChosenIndex >= 0 && ChosenIndex < _options.Count;
}
