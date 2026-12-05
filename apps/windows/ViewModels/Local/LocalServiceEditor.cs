using System.Globalization;
using System.Text;
using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Local;

/// <summary>
/// The Add a service and Edit dialogs: a name, TCP or UDP, and a port, checked as the agent
/// checks them, plus one protocol and port per device. A field says what is wrong only once
/// it was typed in.
/// </summary>
public sealed partial class LocalServiceEditor : ObservableObject
{
    /// <summary>The longest name the agent takes, in characters.</summary>
    public const int MaxNameLength = 64;

    /// <summary>The protocol picker's choices, as indexes.</summary>
    public const int TcpIndex = 0;

    public const int UdpIndex = 1;

    private readonly LocalService? _editing;
    private readonly IReadOnlyList<LocalService> _others;
    private bool _nameTyped;
    private bool _portTyped;

    internal LocalServiceEditor(LocalService? editing, IReadOnlyList<LocalService> others)
    {
        _editing = editing;
        _others = others;
        if (editing?.Service is { } service)
        {
            Name = service.Name;
            TransportIndex = service.Transport == Transport.Udp ? UdpIndex : TcpIndex;
            Port = service.Port.ToString(CultureInfo.CurrentCulture);
            _nameTyped = true;
            _portTyped = true;
        }
        Check();
    }

    public bool IsNew => _editing is null;

    public string Title =>
        _editing?.Service is { } service
            ? Names.Format(Strings.EditServiceTitle, service.Name)
            : Strings.AddServiceTitle;

    public string SaveLabel => IsNew ? Strings.Add : Strings.Save;

    /// <summary>The protocol picker's labels, in index order.</summary>
    public IReadOnlyList<string> TransportNames { get; } =
        [Strings.TransportTcp, Strings.TransportUdp];

    [ObservableProperty]
    public partial string Name { get; set; } = "";

    [ObservableProperty]
    public partial int TransportIndex { get; set; } = TcpIndex;

    [ObservableProperty]
    public partial string Port { get; set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNameError))]
    public partial string? NameError { get; private set; }

    public bool HasNameError => NameError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasPortError))]
    public partial string? PortError { get; private set; }

    public bool HasPortError => PortError is not null;

    /// <summary>Why the agent refused the last save; null before one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasSaveError))]
    public partial string? SaveError { get; internal set; }

    public bool HasSaveError => SaveError is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsSaving { get; internal set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanSave))]
    public partial bool IsValid { get; private set; }

    public bool CanSave => IsValid && !IsSaving;

    partial void OnNameChanged(string value)
    {
        _nameTyped = true;
        Check();
    }

    partial void OnTransportIndexChanged(int value) => Check();

    partial void OnPortChanged(string value)
    {
        _portTyped = true;
        Check();
    }

    /// <summary>The service as it would be saved; null while a field is not valid.</summary>
    internal LocalService? Build()
    {
        if (!IsValid || PortNumber() is not { } port)
        {
            return null;
        }
        return new LocalService
        {
            Service = new ServiceSpec
            {
                Name = Name.Trim(),
                Transport = ChosenTransport(),
                Port = port,
            },
            Announced = _editing?.Announced ?? true,
        };
    }

    private void Check()
    {
        var nameError = NameProblem(Name.Trim());
        var port = PortNumber();
        var portError = port is not { } number ? Strings.ServicePortInvalid
            : Taken(number) ? Names.Format(
                Strings.ServiceDuplicate,
                LocalServiceRow.Endpoint(ChosenTransport(), number))
            : null;
        NameError = _nameTyped ? nameError : null;
        PortError = _portTyped || port is not null ? portError : null;
        IsValid = nameError is null && portError is null;
    }

    /// <summary>The agent's rules for a service name, after the edges are trimmed.</summary>
    private static string? NameProblem(string name)
    {
        if (name.Length == 0)
        {
            return Strings.ServiceNameEmpty;
        }
        if (name.EnumerateRunes().Count() > MaxNameLength)
        {
            return Names.Format(Strings.ServiceNameTooLong, MaxNameLength);
        }
        return name.EnumerateRunes().Any(Rune.IsControl) ? Strings.ServiceNameControl : null;
    }

    private uint? PortNumber()
    {
        var text = Port.Trim();
        return text.Length > 0
            && text.All(char.IsAsciiDigit)
            && uint.TryParse(text, CultureInfo.InvariantCulture, out var port)
            && port is >= 1 and <= ushort.MaxValue
                ? port
                : null;
    }

    private bool Taken(uint port) =>
        _others.Any(other =>
            other.Service?.Transport == ChosenTransport() && other.Service.Port == port);

    private Transport ChosenTransport() =>
        TransportIndex == UdpIndex ? Transport.Udp : Transport.Tcp;
}
