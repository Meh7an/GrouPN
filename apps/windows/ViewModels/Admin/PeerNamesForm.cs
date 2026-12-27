using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Admin;

/// <summary>A name in the Names dialog's list.</summary>
/// <param name="Error">Why the hub refused it; empty while it may be saved.</param>
/// <param name="IsFirst">No line is drawn above it.</param>
public sealed record EditedName(string Name, string Error, bool IsFirst)
{
    public bool HasError => Error.Length > 0;

    /// <summary>"Remove bank".</summary>
    public string RemoveName => Names.Format(Strings.AdminNameRemove, Name);
}

/// <summary>
/// The Names dialog of a peer in Admin (design/screens/ScreenPeerNamesEdit.dc.html): the names an
/// admin gives it besides its own. A name is checked as it is added, Save signs the whole list
/// once, and the hub decides in the end.
/// </summary>
public sealed partial class PeerNamesForm : ObservableObject
{
    /// <summary>The most names a peer can have besides its own.</summary>
    public const int Most = 8;

    /// <summary>
    /// Names that programs look up by themselves (Windows for the last two).
    /// </summary>
    private static readonly string[] Reserved = ["localhost", "wpad", "isatap"];

    private readonly string _hub;
    private readonly List<string> _names;
    // The names the hub has for the peer.
    private IReadOnlyList<string> _before;
    // The hub's peers with their names, to say who has one.
    private IReadOnlyList<AdminPeerRow> _peers;
    // The name in the list that the hub refused, since another peer has it.
    private string? _refused;

    /// <summary>
    /// The dialog for the peer of <paramref name="row"/> on <paramref name="hub"/>, before the
    /// hub's list was read again.
    /// </summary>
    internal PeerNamesForm(AdminPeerRow row, string hub, IReadOnlyList<AdminPeerRow> peers)
    {
        Peer = row.Name;
        _hub = hub;
        _peers = peers;
        _before = row.PeerNames;
        _names = [.. row.PeerNames];
        Render();
    }

    /// <summary>
    /// Raised after a name was added or removed: with the name whose button takes the focus, null
    /// for the field, and what a screen reader says, "cloud added, 3 of 8".
    /// </summary>
    public event EventHandler<(string? Focus, string Spoken)>? Changed;

    public string Peer { get; }

    public string Title => Names.Format(Strings.AdminNamesTitle, Peer);

    public string Intro => Names.Format(Strings.AdminNamesIntro, _hub, Peer);

    /// <summary>Stands in place of the list while it is empty.</summary>
    public string NoneText => Names.Format(Strings.AdminNamesNone, Peer);

    public static string LimitText => Names.Format(Strings.AdminNamesLimit, Most);

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasRows), nameof(IsEmpty), nameof(IsFull), nameof(HasRoom))]
    public partial IReadOnlyList<EditedName> Rows { get; private set; } = [];

    public bool HasRows => Rows.Count > 0;

    public bool IsEmpty => Rows.Count == 0;

    /// <summary>A sentence stands in place of the field.</summary>
    public bool IsFull => Rows.Count >= Most;

    public bool HasRoom => !IsFull;

    /// <summary>"3 of 8", beside the field.</summary>
    [ObservableProperty]
    public partial string Count { get; private set; } = "";

    [ObservableProperty]
    public partial string Input { get; set; } = "";

    /// <summary>Why the typed name was not added; cleared once it changes.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasInputError), nameof(ShowsHint))]
    public partial string? InputError { get; private set; }

    public bool HasInputError => InputError is not null;

    /// <summary>The field's hint shows until an error takes its place.</summary>
    public bool ShowsHint => InputError is null;

    /// <summary>Why the list was not read or saved, above it.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    /// <summary>
    /// The hub's list is being read, so nothing is added, removed or saved yet.
    /// </summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit))]
    public partial bool IsReading { get; private set; } = true;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanEdit), nameof(CanType), nameof(Note))]
    public partial bool IsSaving { get; private set; }

    /// <summary>Whether names may be added and removed now.</summary>
    public bool CanEdit => !IsReading && !IsSaving;

    public bool CanType => !IsSaving;

    /// <summary>The line under the list: what Save does, or that it is on its way.</summary>
    public string Note => IsSaving ? Strings.AdminNamesSaving : Strings.AdminSignsNote;

    [ObservableProperty]
    public partial bool CanAdd { get; private set; }

    /// <summary>
    /// Something changed, a typed name included, and nothing in the list or the field is wrong.
    /// </summary>
    [ObservableProperty]
    public partial bool CanSave { get; private set; }

    private string Typed => _names.Count < Most ? Input.Trim() : "";

    private bool IsChanged => !_names.ToHashSet(StringComparer.Ordinal).SetEquals(_before);

    partial void OnInputChanged(string value)
    {
        InputError = null;
        Render();
    }

    private void Render()
    {
        IReadOnlyList<EditedName> rows =
            [.. _names.Select((name, index) => new EditedName(name, ErrorOf(name), index == 0))];
        // The same rows again would drop the focus of their buttons.
        if (!Rows.SequenceEqual(rows))
        {
            Rows = rows;
        }
        Count = Names.Format(Strings.AdminNamesCount, _names.Count, Most);
        CanAdd = CanEdit && Typed.Length > 0 && InputError is null;
        CanSave = CanEdit && InputError is null && _refused is null
            && (Typed.Length > 0 || IsChanged);
    }

    private string ErrorOf(string name) =>
        name != _refused ? ""
            : OwnerOf(name) is not { } owner ? Names.Format(Strings.ErrorNameTaken, name)
            : owner == name ? Names.Format(Strings.AdminNameLostToPeer, name)
            : Names.Format(Strings.AdminNameLost, name, owner);

    /// <summary>The other peer that has a name, as its own or by hand.</summary>
    private string? OwnerOf(string name) =>
        _peers.FirstOrDefault(row => row.Name != Peer && row.Has(name))?.Name;

    /// <summary>Adds the typed name, or says under the field why it can't be one.</summary>
    public bool Add()
    {
        if (!CanAdd)
        {
            return false;
        }
        var name = Typed;
        InputError = Check(name);
        if (InputError is not null)
        {
            Render();
            return false;
        }
        _names.Add(name);
        Input = "";
        Render();
        Changed?.Invoke(this, (null, Names.Format(Strings.AdminNameAdded, name, Count)));
        return true;
    }

    private string? Check(string name) =>
        AddPeerForm.CheckName(name) is { } invalid ? invalid
            : Reserved.Contains(name) ? Names.Format(Strings.AdminNameReserved, name)
            : name == Peer || _names.Contains(name)
                ? Names.Format(Strings.AdminNameTwice, Peer, name)
            : OwnerOf(name) is { } owner ? Names.Used(name, owner)
            : null;

    /// <summary>Removes a name; the next one takes the focus, else the field.</summary>
    public void Remove(string name)
    {
        var place = _names.IndexOf(name);
        if (!CanEdit || place < 0)
        {
            return;
        }
        _names.RemoveAt(place);
        if (_refused == name)
        {
            _refused = null;
        }
        Render();
        Changed?.Invoke(this, (_names.ElementAtOrDefault(place), ""));
    }

    /// <summary>
    /// Starts to save: a name typed but not added counts as added. Null when nothing is to be
    /// saved, or the typed name can't be one.
    /// </summary>
    internal AdminAction? BeginSave()
    {
        if (!CanSave || (Typed.Length > 0 && !Add()))
        {
            return null;
        }
        Error = null;
        IsSaving = true;
        Render();
        return new AdminAction
        {
            SetPeerNames = new AdminAction.Types.SetPeerNames { Name = Peer, Names = { _names } },
        };
    }

    /// <summary>
    /// Takes a name of the list that another peer has. The hub's list is read again first, to say
    /// who: <see cref="FinishRead"/> ends the save. False for a name that is not in the list.
    /// </summary>
    internal bool Refuse(string taken)
    {
        if (!_names.Contains(taken))
        {
            return false;
        }
        _refused = taken;
        return true;
    }

    /// <summary>Takes that the hub has the names now, so the dialog may close.</summary>
    internal void FinishSave()
    {
        IsSaving = false;
        _before = [.. _names];
        Render();
    }

    /// <summary>Takes why nothing was saved.</summary>
    internal void Fail(string? reason)
    {
        IsSaving = false;
        Error = reason;
        Render();
    }

    /// <summary>
    /// Takes the hub's list, or with <paramref name="failure"/> why it could not be read. What was
    /// changed here stays.
    /// </summary>
    internal void FinishRead(IReadOnlyList<AdminPeerRow> rows, string? failure)
    {
        var wasReading = IsReading;
        var wasChanged = IsChanged;
        IsReading = false;
        if (_refused is not null)
        {
            IsSaving = false;
        }
        if (failure is null)
        {
            _peers = rows;
            if (rows.FirstOrDefault(row => row.Name == Peer) is { } peer)
            {
                _before = peer.PeerNames;
                if (!wasChanged)
                {
                    _names.Clear();
                    _names.AddRange(peer.PeerNames);
                }
            }
        }
        else if (wasReading)
        {
            Error = failure;
        }
        Render();
    }

    /// <summary>The name in the list that the hub refused; null without one.</summary>
    public string? Refused => _refused;
}
