using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Status;

/// <summary>
/// The exit route dialog (design/screens/ScreenRouting.dc.html): every route, the ones the
/// device cannot use yet shown off with the reason, and a button that names the choice.
/// </summary>
public sealed partial class ExitPicker : ObservableObject
{
    private readonly IReadOnlyList<Exit> _offered;

    public ExitPicker(IReadOnlyList<Exit> offered, Exit current)
    {
        _offered = offered;
        Current = current;
        Chosen = current;
    }

    /// <summary>The route in use when the dialog opened.</summary>
    public Exit Current { get; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(UseLabel))]
    [NotifyPropertyChangedFor(nameof(CanUse))]
    public partial Exit Chosen { get; set; }

    public bool IsRealityOffered => _offered.Contains(Exit.Reality);

    public bool IsCdnOffered => _offered.Contains(Exit.Cdn);

    public bool IsCdnNoteVisible => !IsCdnOffered;

    public string UseLabel => Names.Format(Strings.UseExit, Names.For(Chosen));

    /// <summary>Whether the button switches: a usable route other than the current one.</summary>
    public bool CanUse => Chosen != Current && _offered.Contains(Chosen);
}
