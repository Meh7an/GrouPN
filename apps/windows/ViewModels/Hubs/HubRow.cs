using CommunityToolkit.Mvvm.ComponentModel;

namespace GrouPN.ViewModels.Hubs;

/// <summary>What a hub's button does.</summary>
public enum HubAction
{
    /// <summary>No button: the selected hub disconnects on Status, not here.</summary>
    None,
    Connect,
    Disconnect,
    /// <summary>Stops a connect in progress.</summary>
    Cancel,
}

/// <summary>
/// A hub's row on the Hubs page. The same row lives as long as its hub is on the device and
/// changes with each status, so the page keeps the keyboard focus where it was.
/// </summary>
public sealed partial class HubRow(string id) : ObservableObject
{
    public string Id { get; } = id;

    [ObservableProperty]
    [NotifyPropertyChangedFor(
        nameof(MoreName),
        nameof(ActionName),
        nameof(SelectLabel),
        nameof(CopyLabel),
        nameof(RenameLabel),
        nameof(RemoveLabel))]
    public partial string Name { get; internal set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanBeSelected), nameof(RemoveLabel))]
    public partial bool IsSelected { get; internal set; }

    public bool CanBeSelected => !IsSelected;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(IsUnreachable))]
    public partial HubState State { get; internal set; }

    /// <summary>The state line shows as an error, with an icon.</summary>
    public bool IsUnreachable => State == HubState.Unreachable;

    /// <summary>"Connected · LAN only", "Off · 1 rule still uses it".</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(Description))]
    public partial string StateLine { get; internal set; } = "";

    /// <summary>
    /// The line under a hub that needs a word more: why it did not connect, or that
    /// GrouPN keeps trying.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNote), nameof(Description))]
    public partial string? Note { get; internal set; }

    public bool HasNote => Note is not null;

    [ObservableProperty]
    public partial bool IsNoteError { get; internal set; }

    /// <summary>What a screen reader says after the name: the state, then the note.</summary>
    public string Description => Note is { } note ? $"{StateLine}. {note}" : StateLine;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasAction), nameof(ActionLabel), nameof(ActionName))]
    public partial HubAction Action { get; internal set; }

    public bool HasAction => Action != HubAction.None;

    public string ActionLabel => Action switch
    {
        HubAction.Connect => Strings.ActionConnect,
        HubAction.Cancel => Strings.ActionCancel,
        _ => Strings.ActionDisconnect,
    };

    /// <summary>The button's accessible name: "Disconnect office".</summary>
    public string ActionName => Names.Format(
        Action switch
        {
            HubAction.Connect => Strings.ConnectHub,
            HubAction.Cancel => Strings.CancelHub,
            _ => Strings.DisconnectHub,
        },
        Name);

    /// <summary>This device's address on the hub.</summary>
    [ObservableProperty]
    public partial string Address { get; internal set; } = "";

    public string MoreName => Names.Format(Strings.HubMore, Name);

    public string SelectLabel => Names.Format(Strings.SelectHub, Name);

    public string CopyLabel => Names.Format(Strings.CopyAddressOn, Name);

    public string RenameLabel => Names.Format(Strings.RenameHubItem, Name);

    /// <summary>The Remove item; the selected hub's is off and says why.</summary>
    public string RemoveLabel => Names.Format(
        IsSelected ? Strings.RemoveHubSelected : Strings.RemoveHubItem,
        Name);

    /// <summary>
    /// Raises the selection's change even when it stayed the same: a radio button the user
    /// moved keeps its own mark until its binding is told again.
    /// </summary>
    internal void ShowSelectionAgain() => OnPropertyChanged(nameof(IsSelected));
}

/// <summary>The Rename dialog: a name checked as it is typed, and the agent's refusal.</summary>
public sealed partial class HubRename : ObservableObject
{
    private string? _refusal;

    internal HubRename(string id, string name)
    {
        Id = id;
        Name = name;
        Input = name;
    }

    public string Id { get; }

    /// <summary>The name the hub has now.</summary>
    public string Name { get; }

    public string Title => Names.Format(Strings.RenameHubTitle, Name);

    public string RulesNote => Names.Format(Strings.RenameHubNote, Name);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial string Input { get; set; } = "";

    /// <summary>What is wrong with the name typed, or why the agent refused it.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsSaving { get; internal set; }

    public bool CanSave => !IsSaving
        && HubText.NameProblem(Input) is null
        && !string.Equals(Input.Trim(), Name, StringComparison.OrdinalIgnoreCase);

    internal void Refuse(string reason)
    {
        _refusal = reason;
        Check();
    }

    partial void OnInputChanged(string value)
    {
        _refusal = null;
        Check();
    }

    private void Check() => Error = HubText.NameProblem(Input) ?? _refusal;
}

/// <summary>The question before a hub is removed.</summary>
/// <param name="RulesNote">What happens to the rules that name the hub; null without any.</param>
public sealed record HubRemoval(string Id, string Name, string? RulesNote)
{
    public string Title => Names.Format(Strings.RemoveHubTitle, Name);

    public string Body => Names.Format(Strings.RemoveHubBody, Name);

    public string RemoveLabel => Names.Format(Strings.RemoveHub, Name);
}
