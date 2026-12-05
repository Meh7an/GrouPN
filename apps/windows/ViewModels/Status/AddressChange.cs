using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Status;

/// <summary>
/// The Change my address dialog (design/screens/ScreenRouting.dc.html): the overlay's prefix, a
/// host number typed or picked from the server's free ones, and the agent's answer. A number
/// another peer holds is sent anyway, so the server names that peer; it refuses before anything
/// on this device changes.
/// </summary>
public sealed partial class AddressChange : ObservableObject
{
    /// <summary>How many free numbers the field suggests at once.</summary>
    public const int MaxSuggestions = 8;

    private const uint MinHost = 2;
    private const uint MaxHost = 254;

    private readonly IAgentGateway _gateway;
    private readonly uint _current;
    private IReadOnlyList<uint> _free = [];

    public AddressChange(IAgentGateway gateway, string current)
    {
        _gateway = gateway;
        Current = current;
        var dot = current.LastIndexOf('.');
        Prefix = current[..(dot + 1)];
        _current = uint.TryParse(current[(dot + 1)..], CultureInfo.InvariantCulture, out var host)
            ? host
            : 0;
    }

    /// <summary>The address this device has now.</summary>
    public string Current { get; }

    /// <summary>"10.66.0.", shown before the field.</summary>
    public string Prefix { get; }

    public string Intro => Names.Format(Strings.AddressChangeNow, Current);

    [ObservableProperty]
    public partial string Input { get; set; } = "";

    /// <summary>Why the number cannot be used; null while it can or the field is empty.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasFieldError), nameof(CanChange))]
    public partial string? FieldError { get; private set; }

    public bool HasFieldError => FieldError is not null;

    /// <summary>A refusal not about the number, or a failed read of the free ones.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasError))]
    public partial string? Error { get; private set; }

    public bool HasError => Error is not null;

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange), nameof(CanEdit))]
    public partial bool IsChanging { get; private set; }

    public bool CanEdit => !IsChanging;

    /// <summary>Free host numbers that start with what is typed, lowest first.</summary>
    [ObservableProperty]
    public partial IReadOnlyList<string> Suggestions { get; private set; } = [];

    /// <summary>The number to move to; null while the field is empty or not valid.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CanChange))]
    public partial uint? Host { get; private set; }

    public bool CanChange => !IsChanging && Host is not null && FieldError is null;

    /// <summary>The address the agent moved this device to; null until it did.</summary>
    public string? Moved { get; private set; }

    partial void OnInputChanged(string value)
    {
        Validate(value);
        Suggestions = Suggest(value);
    }

    /// <summary>Reads the free host numbers for the suggestions.</summary>
    public async Task LoadAsync()
    {
        try
        {
            var response = await _gateway.ListFreeAddressesAsync(CancellationToken.None);
            if (response.Error is { } error)
            {
                Error = Names.For(error);
                return;
            }
            _free = [.. response.Free.Hosts.Select(host => host.Number)];
            Error = _free.Count == 0 ? Strings.ErrorPoolFull : null;
            Suggestions = Suggest(Input);
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    /// <summary>
    /// Asks the agent to move this device. Returns true once it moved; otherwise the reason shows
    /// on the field or above it.
    /// </summary>
    public async Task<bool> ChangeAsync()
    {
        if (!CanChange || Host is not { } host)
        {
            return false;
        }
        IsChanging = true;
        Error = null;
        try
        {
            var response = await _gateway.RequestAddressAsync(host, CancellationToken.None);
            if (response.Error is { } error)
            {
                ShowRefusal(error);
                return false;
            }
            var leased = response.Lease.Host?.Address;
            Moved = string.IsNullOrEmpty(leased)
                ? Prefix + host.ToString(CultureInfo.InvariantCulture)
                : leased;
            return true;
        }
        catch (AgentUnavailableException)
        {
            // The deadline or a lost agent can come after the server moved this device.
            Error = ProductInfo.Fill(Strings.AddressChangeUnknown);
            return false;
        }
        catch (AgentException)
        {
            Error = ProductInfo.Fill(Strings.ErrorRefused);
            return false;
        }
        finally
        {
            IsChanging = false;
        }
    }

    private void ShowRefusal(Error error)
    {
        var text = Names.For(error);
        if (error.Server?.CodeCase == ApiError.CodeOneofCase.AddressTaken)
        {
            FieldError = text;
        }
        else
        {
            Error = text;
        }
    }

    private void Validate(string text)
    {
        var trimmed = text.Trim();
        if (trimmed.Length == 0)
        {
            Host = null;
            FieldError = null;
            return;
        }
        if (!trimmed.All(char.IsAsciiDigit)
            || !uint.TryParse(trimmed, CultureInfo.InvariantCulture, out var host)
            || host is < MinHost or > MaxHost)
        {
            Host = null;
            FieldError = Strings.AddressNotANumber;
            return;
        }
        Host = host;
        FieldError = host == _current ? Names.Format(Strings.AddressIsCurrent, Current) : null;
    }

    private List<string> Suggest(string text)
    {
        var typed = text.Trim();
        return [.. _free
            .Select(host => host.ToString(CultureInfo.InvariantCulture))
            .Where(host => host.StartsWith(typed, StringComparison.Ordinal) && host != typed)
            .Take(MaxSuggestions)];
    }
}
