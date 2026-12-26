using System.Globalization;
using CommunityToolkit.Mvvm.ComponentModel;
using CommunityToolkit.Mvvm.Input;
using Google.Protobuf.WellKnownTypes;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Hubs;
using GrouPN.ViewModels.Network;
using State = GrouPN.Agent.V1.ConnectionState.StateOneofCase;

namespace GrouPN.ViewModels.Status;

/// <summary>
/// The Status view, the tray menu, the tooltip and the popup, all read from one agent status.
/// Every property is recomputed on each status; nothing is changed ahead of the agent.
/// </summary>
public sealed partial class StatusViewModel : ObservableObject
{
    /// <summary>The longest tooltip Windows shows.</summary>
    public const int MaxTooltipLength = 127;

    /// <summary>How long a send-only stream goes unanswered before Status says so.</summary>
    public static readonly TimeSpan StaleStreamTime = TimeSpan.FromSeconds(15);

    private static readonly TimeSpan CopiedNoticeTime = TimeSpan.FromSeconds(2);

    /// <summary>How short the tooltip cuts hub names before it gives up on fitting.</summary>
    private const int MinTooltipNameLength = 6;

    private readonly IAgentGateway _gateway;
    private readonly IClipboard _clipboard;
    private readonly TimeProvider _time;
    private readonly CultureInfo _culture;
    private readonly Delay _delay;
    private AgentStatus? _status;
    private bool _reachable;
    private bool _reconnecting;
    private bool _switching;
    private int _copies;

    public StatusViewModel(
        IAgentGateway gateway,
        IClipboard clipboard,
        TimeProvider time,
        CultureInfo culture,
        Delay delay)
    {
        _gateway = gateway;
        _clipboard = clipboard;
        _time = time;
        _culture = culture;
        _delay = delay;
        Refresh();
    }

    [ObservableProperty]
    public partial HeroState HeroState { get; private set; }

    [ObservableProperty]
    public partial HeroAction HeroAction { get; private set; }

    [ObservableProperty]
    public partial string ActionLabel { get; private set; } = "";

    [ObservableProperty]
    public partial string Title { get; private set; } = "";

    [ObservableProperty]
    public partial string Subtitle { get; private set; } = "";

    [ObservableProperty]
    public partial IReadOnlyList<RouteLine> Routes { get; private set; } = [];

    /// <summary>The route figure's one accessible name, listing every route.</summary>
    [ObservableProperty]
    public partial string RoutesName { get; private set; } = "";

    /// <summary>The profile in use or to connect with, as a picker index; -1 for none.</summary>
    [ObservableProperty]
    public partial int ProfileIndex { get; private set; } = -1;

    [ObservableProperty]
    public partial string ProfilePickerName { get; private set; } = "";

    [ObservableProperty]
    public partial bool IsConnectWithVisible { get; private set; }

    [ObservableProperty]
    public partial bool IsProfileHintVisible { get; private set; }

    /// <summary>
    /// Whether the profile and exit route pickers take a change now: a profile is imported, the
    /// agent answers, the tunnel is not starting or coming back, and no switch is in flight.
    /// </summary>
    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(SelectProfileCommand))]
    [NotifyCanExecuteChangedFor(nameof(SelectExitCommand))]
    public partial bool CanSwitch { get; private set; }

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(CopyAddressCommand))]
    public partial string? Address { get; private set; }

    [ObservableProperty]
    public partial bool IsAddressRowVisible { get; private set; }

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasAddressNote))]
    public partial string? AddressNote { get; private set; }

    // XAML binds these flags rather than testing the strings: x:Bind does not call a function
    // again once its argument turns null, which left an empty error banner on screen.
    public bool HasAddressNote => AddressNote is not null;

    /// <summary>
    /// Whether this device may ask for another address now: connected in LAN or Full, with the
    /// agent answering and no switch in flight, as the agent requires.
    /// </summary>
    [ObservableProperty]
    public partial bool CanChangeAddress { get; private set; }

    /// <summary>The address row's menu item, saying why it is off when it is.</summary>
    [ObservableProperty]
    public partial string ChangeAddressLabel { get; private set; } = "";

    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(CopyButtonLabel))]
    public partial bool IsAddressCopied { get; private set; }

    /// <summary>The tray popup's copy button, which says so for a moment after a copy.</summary>
    public string CopyButtonLabel => IsAddressCopied ? Strings.AddressCopied : Strings.CopyAddress;

    [ObservableProperty]
    public partial Exit Exit { get; private set; } = Exit.Reality;

    [ObservableProperty]
    public partial string ExitName { get; private set; } = "";

    /// <summary>The exit routes the device can use, for the tray's Exit route submenu.</summary>
    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(SelectExitCommand))]
    public partial IReadOnlyList<Exit> Exits { get; private set; } = [];

    [ObservableProperty]
    public partial bool IsExitRowVisible { get; private set; }

    [ObservableProperty]
    public partial string RulesSummary { get; private set; } = "";

    [ObservableProperty]
    public partial bool IsRulesRowVisible { get; private set; }

    /// <summary>"1 service kept while off", beside a link to Services.</summary>
    [ObservableProperty]
    public partial string KeptSummary { get; private set; } = "";

    [ObservableProperty]
    public partial bool IsKeptRowVisible { get; private set; }

    /// <summary>The Network row: hidden while the agent lists no adapter.</summary>
    [ObservableProperty]
    public partial bool IsNetworkRowVisible { get; private set; }

    [ObservableProperty]
    public partial string NetworkName { get; private set; } = "";

    [ObservableProperty]
    public partial string NetworkDetail { get; private set; } = "";

    /// <summary>No adapter can carry anything: the row reads as an error.</summary>
    [ObservableProperty]
    public partial bool IsNetworkDown { get; private set; }

    /// <summary>The preferred adapter is passed over, and why.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNetworkWarning))]
    public partial string? NetworkWarning { get; private set; }

    public bool HasNetworkWarning => NetworkWarning is not null;

    /// <summary>How far adapter rules apply here; null where they apply exactly.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNetworkEnforcement))]
    public partial string? NetworkEnforcement { get; private set; }

    public bool HasNetworkEnforcement => NetworkEnforcement is not null;

    /// <summary>"2 apps have their own adapters", in every state; null without one.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasNetworkApps))]
    public partial string? NetworkApps { get; private set; }

    public bool HasNetworkApps => NetworkApps is not null;

    /// <summary>The label over the profile picker while off: "Connect home with".</summary>
    [ObservableProperty]
    public partial string ConnectWithLabel { get; private set; } = "";

    /// <summary>The address row's label: "My address on home".</summary>
    [ObservableProperty]
    public partial string AddressLabel { get; private set; } = "";

    /// <summary>The Hubs row, and the popup's hubs line: hidden with one hub.</summary>
    [ObservableProperty]
    public partial bool IsHubsRowVisible { get; private set; }

    /// <summary>"2 of 3 connected".</summary>
    [ObservableProperty]
    public partial string HubsSummary { get; private set; } = "";

    /// <summary>The hubs besides the selected one that can't be reached.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasHubsProblem))]
    public partial string? HubsProblem { get; private set; }

    public bool HasHubsProblem => HubsProblem is not null;

    /// <summary>The tray popup's line: "2 of 3 hubs connected".</summary>
    [ObservableProperty]
    public partial string PopupHubsLine { get; private set; } = "";

    /// <summary>The tray's Hubs submenu, by slot; empty with one hub, which has none.</summary>
    [ObservableProperty]
    public partial IReadOnlyList<TrayHub> TrayHubs { get; private set; } = [];

    /// <summary>
    /// The tray's and the popup's connect item, naming the hub it acts on where there are
    /// several: "Disconnect home".
    /// </summary>
    [ObservableProperty]
    public partial string TrayActionLabel { get; private set; } = "";

    /// <summary>Whether any row under the hero shows.</summary>
    [ObservableProperty]
    public partial bool IsInfoCardVisible { get; private set; }

    [ObservableProperty]
    public partial bool IsDownBannerVisible { get; private set; }

    /// <summary>Whether a part the agent supervises keeps stopping: Status's warning.</summary>
    [ObservableProperty]
    public partial bool IsCrashLoopBannerVisible { get; private set; }

    /// <summary>
    /// The stream to the agent ended and the app is asking again: the last status stays on
    /// screen with its controls off, under "Reconnecting to the GrouPN service…".
    /// </summary>
    [ObservableProperty]
    public partial bool IsServiceReconnecting { get; private set; }

    /// <summary>Why the last action or switch was refused; null when it was not.</summary>
    [ObservableProperty]
    [NotifyPropertyChangedFor(nameof(HasActionError))]
    public partial string? ActionError { get; private set; }

    public bool HasActionError => ActionError is not null;

    /// <summary>Whether a profile is imported; false means first run.</summary>
    [ObservableProperty]
    public partial bool HasProfile { get; private set; }

    [ObservableProperty]
    [NotifyCanExecuteChangedFor(nameof(HeroCommand))]
    public partial bool IsReachable { get; private set; }

    [ObservableProperty]
    public partial TrayMark TrayMark { get; private set; }

    /// <summary>The tray menu's first, disabled line.</summary>
    [ObservableProperty]
    public partial string TrayLine { get; private set; } = "";

    [ObservableProperty]
    public partial string Tooltip { get; private set; } = "";

    [ObservableProperty]
    public partial string QuitLabel { get; private set; } = "";

    [ObservableProperty]
    public partial string CopyAddressMenuLabel { get; private set; } = "";

    /// <summary>The tray popup's line: "Exit route REALITY · 10.66.0.21".</summary>
    [ObservableProperty]
    public partial string PopupExitLine { get; private set; } = "";

    /// <summary>Takes a status from the agent's stream.</summary>
    public void Apply(AgentStatus status)
    {
        _status = status;
        _reachable = true;
        _reconnecting = false;
        Refresh();
    }

    /// <summary>
    /// Notes that the status stream ended and the app is asking again. The last status stays
    /// on screen and in the tray; only the controls go off.
    /// </summary>
    public void SetServiceReconnecting()
    {
        _reachable = false;
        _reconnecting = true;
        Refresh();
    }

    /// <summary>Notes that the agent stopped answering; the last status stays on screen.</summary>
    public void SetUnreachable()
    {
        _reachable = false;
        _reconnecting = false;
        Refresh();
    }

    /// <summary>
    /// Says why a change to the hubs made away from their page was refused; null clears it.
    /// </summary>
    public void ShowRefusal(string? reason) => ActionError = reason;

    /// <summary>The profile in use, or the one the next connect uses.</summary>
    internal Profile? ProfileInUse =>
        ProfileIndex >= 0 && ProfileIndex < Names.Profiles.Count
            ? Names.Profiles[ProfileIndex]
            : null;

    private bool CanHero() => IsReachable;

    [RelayCommand(CanExecute = nameof(CanHero))]
    private async Task HeroAsync()
    {
        ActionError = null;
        try
        {
            var error = HeroAction == HeroAction.Connect
                ? (await _gateway.ConnectAsync(CancellationToken.None)).Error
                : (await _gateway.DisconnectAsync(CancellationToken.None)).Error;
            ActionError = error is null ? null : Names.For(error);
        }
        catch (AgentException)
        {
            ActionError = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
    }

    /// <summary>The tray's Exit route item: the name, and why a route not offered is off.</summary>
    public string ExitMenuLabel(Exit exit) =>
        Exits.Contains(exit)
            ? Names.For(exit)
            : Names.Format(Strings.MenuExitNotSetUp, Names.For(exit));

    /// <summary>
    /// A profile picker moved to <paramref name="index"/>. A move its binding made, back to the
    /// profile in use, sends nothing.
    /// </summary>
    public void PickProfileAt(int index)
    {
        if (index >= 0 && index < Names.Profiles.Count && index != ProfileIndex)
        {
            SelectProfileCommand.Execute(Names.Profiles[index]);
        }
    }

    /// <summary>The exit route dialog's choices, starting at the route in use.</summary>
    public ExitPicker CreateExitPicker() => new(Exits, Exit);

    /// <summary>The Change my address dialog; null when there is no address to change.</summary>
    public AddressChange? CreateAddressChange() =>
        CanChangeAddress && Address is { } address ? new AddressChange(_gateway, address) : null;

    // The tray's items take their enabled state from these, so they match what Render sets.
    private bool CanSelectProfile() => CanSwitch;

    private bool CanSelectExit(Exit exit) => CanSwitch && Exits.Contains(exit);

    [RelayCommand(CanExecute = nameof(CanSelectProfile))]
    private Task SelectProfileAsync(Profile profile) =>
        SwitchAsync(
            Names.IndexOf(profile) == ProfileIndex,
            async () => (await _gateway.SetProfileAsync(profile, CancellationToken.None)).Error);

    [RelayCommand(CanExecute = nameof(CanSelectExit))]
    private Task SelectExitAsync(Exit exit) =>
        SwitchAsync(
            exit == Exit,
            async () => (await _gateway.SetExitAsync(exit, CancellationToken.None)).Error);

    /// <summary>
    /// Sends one switch and shows the agent's answer. Whatever the answer, every picker then
    /// shows the selection the agent reports, so one the user moved goes back after a refusal.
    /// </summary>
    private async Task SwitchAsync(bool unchanged, Func<Task<Error?>> call)
    {
        if (unchanged || !CanSwitch)
        {
            ShowSelectionAgain();
            return;
        }
        _switching = true;
        ActionError = null;
        Refresh();
        try
        {
            var error = await call();
            ActionError = error is null ? null : Names.For(error);
        }
        catch (AgentException)
        {
            ActionError = ProductInfo.Fill(Strings.ErrorUnavailable);
        }
        finally
        {
            _switching = false;
            Refresh();
            ShowSelectionAgain();
        }
    }

    /// <summary>
    /// Raises the selection's change even when its value is the same: a picker the user moved
    /// holds its own index until its binding is told again.
    /// </summary>
    private void ShowSelectionAgain()
    {
        OnPropertyChanged(nameof(ProfileIndex));
        OnPropertyChanged(nameof(Exit));
    }

    private bool CanCopyAddress() => Address is not null;

    [RelayCommand(CanExecute = nameof(CanCopyAddress), AllowConcurrentExecutions = true)]
    private async Task CopyAddressAsync()
    {
        if (Address is null)
        {
            return;
        }
        _clipboard.SetText(Address);
        IsAddressCopied = true;
        var copy = ++_copies;
        await _delay(CopiedNoticeTime, CancellationToken.None);
        // A newer copy keeps the notice up for its own full time.
        if (copy == _copies)
        {
            IsAddressCopied = false;
        }
    }

    private void Refresh()
    {
        var status = _status ?? new AgentStatus();
        var connection = status.Connection ?? new ConnectionState();
        var rules = status.Rules ?? new RuleCounts();
        var selection = ActiveSelection(connection) ?? status.Selection;
        var profile = selection?.Profile;
        var kept = status.ServicesKept;
        var hubs = new StatusHubs(status.Profiles);
        var activeApps = AdapterText.ActiveApps(status);
        var hero = Hero(connection.StateCase, rules, kept, activeApps);
        // Always rules and kept services say already that GrouPN is not idle while off.
        var isNamed = hero == HeroState.OffRules && rules.Always == 0 && kept == 0;
        var namedApps = isNamed ? activeApps : 0;
        // While the app asks the agent again, the tray keeps showing the last status.
        var away = !_reachable && !_reconnecting;
        var crashLoop = status.Health?.Processes.Any(
            part => part.Health?.StateCase == ProcessHealth.StateOneofCase.CrashLoop) == true;

        HasProfile = status.Selection is not null;
        IsReachable = _reachable;
        IsServiceReconnecting = _reconnecting;
        HeroState = hero;
        HeroAction = hero switch
        {
            HeroState.Off or HeroState.OffRules => HeroAction.Connect,
            HeroState.Connecting => HeroAction.Cancel,
            _ => HeroAction.Disconnect,
        };
        ActionLabel = HeroAction switch
        {
            HeroAction.Connect => Strings.ActionConnect,
            HeroAction.Cancel => Strings.ActionCancel,
            _ => Strings.ActionDisconnect,
        };
        TrayActionLabel = hubs.Selected is { } acted
            ? Names.Format(
                HeroAction switch
                {
                    HeroAction.Connect => Strings.ConnectHub,
                    HeroAction.Cancel => Strings.CancelHub,
                    _ => Strings.DisconnectHub,
                },
                acted)
            : ActionLabel;
        var off = hero is HeroState.Off or HeroState.OffRules;
        var othersUp = hubs.Others(HubState.Connected);
        Title = HubTitle(hero, hubs.Selected) ?? HeroTitle(hero, rules, kept, namedApps);
        Subtitle = StaleSince(connection, status.Health) is { } since
            ? Names.Format(Strings.SubtitleNoReply, When(since))
            : off && othersUp.Count > 0
                ? StatusHubs.StayConnected(othersUp)
                : HeroSubtitle(hero, connection, profile, rules, kept);

        Exit = selection?.Exit ?? Exit.Reality;
        ExitName = Names.For(Exit);
        Exits = [.. status.Exits];
        Routes = RouteLines(hero, status.Routes ?? new Routes(), rules, kept, hubs);
        RoutesName = Names.Format(
            Strings.RoutesName,
            string.Join(Strings.RoutesSeparator, Routes.Select(line => line.Label)));

        ProfileIndex = Names.IndexOf(profile);
        ProfilePickerName = off ? Strings.ProfilePickerOff : Strings.ProfilePicker;
        IsConnectWithVisible = off;
        ConnectWithLabel = hubs.Selected is { } connects
            ? Names.Format(Strings.ConnectHubWith, connects)
            : Strings.ConnectWith;
        IsProfileHintVisible = hero is HeroState.Connecting or HeroState.Reconnecting;
        CanSwitch = _reachable && HasProfile && !_switching && !IsProfileHintVisible;

        Address = status.HasAddress ? status.Address : null;
        AddressLabel = hubs.Selected is { } addressed
            ? Names.Format(Strings.MyAddressOn, addressed)
            : Strings.MyAddress;
        IsAddressRowVisible = Address is not null && hero != HeroState.Down;
        AddressNote = off ? Strings.AddressNoteOff : null;
        var internet = profile == Profile.Internet;
        CanChangeAddress = _reachable
            && !_switching
            && Address is not null
            && hero == HeroState.Connected
            && !internet;
        ChangeAddressLabel = CanChangeAddress ? Strings.ChangeMyAddress
            : internet ? Strings.ChangeMyAddressInternet
            : Strings.ChangeMyAddressNotUp;
        IsExitRowVisible =
            hero is HeroState.Connected or HeroState.Connecting or HeroState.Reconnecting;
        RulesSummary = Summary(rules);
        IsRulesRowVisible = off || hero == HeroState.Connected;
        IsKeptRowVisible = kept > 0 && (off || hero == HeroState.Connected);
        KeptSummary = off
            ? Plural(kept, Strings.KeptWhileOffOne, Strings.KeptWhileOffMany)
            : Plural(kept, Strings.KeptInInternetOne, Strings.KeptInInternetMany);
        var network = HasProfile
            ? AdapterText.Summarize([.. status.Adapters], status.AdapterEnforcement)
            : null;
        IsNetworkRowVisible = network is not null;
        NetworkName = network?.Name ?? "";
        NetworkDetail = network?.Detail ?? "";
        IsNetworkDown = network?.IsDown == true;
        NetworkWarning = network?.Warning;
        NetworkEnforcement = network?.Enforcement;
        NetworkApps = activeApps > 0
            ? Plural(activeApps, Strings.AppsHaveAdaptersOne, Strings.AppsHaveAdaptersMany)
            : null;
        IsHubsRowVisible = hubs.AreSeveral;
        HubsSummary = Names.Format(Strings.HubsConnected, hubs.Connected, hubs.Count);
        HubsProblem = hubs.Others(HubState.Unreachable) is { Count: > 0 } lost
            ? StatusHubs.CantBeReached(lost)
            : null;
        PopupHubsLine = Names.Format(Strings.PopupHubs, hubs.Connected, hubs.Count);
        TrayHubs = hubs.Tray();
        IsInfoCardVisible = IsAddressRowVisible || IsExitRowVisible || IsRulesRowVisible
            || IsNetworkRowVisible || IsHubsRowVisible;
        IsDownBannerVisible = hero == HeroState.Down;
        IsCrashLoopBannerVisible = !away && HasProfile && crashLoop;

        // Another hub's LAN still uses the VPN, as always rules would.
        TrayMark = away || !HasProfile ? TrayMark.Off
            : hero == HeroState.Off && othersUp.Count > 0 ? TrayMark.OffRules
            : Mark(hero);
        TrayLine = Names.Format(
            Strings.TrayLine,
            ProductInfo.Name,
            TrayState(hero, profile, away, hubs.Selected, namedApps));
        Tooltip = TooltipText(hero, connection, profile, rules, namedApps, away, crashLoop);
        QuitLabel = ProductInfo.Fill(
            !away && (!off || hubs.IsAnyOn) ? Strings.QuitVpnStaysOn : Strings.Quit);
        CopyAddressMenuLabel = Address is null
            ? Strings.MenuCopyAddressNone
            : Names.Format(Strings.MenuCopyAddress, Address);
        var exitLine = Names.Format(Strings.PopupExitLine, Strings.ExitRoute, ExitName);
        PopupExitLine = Address is null
            ? exitLine
            : Names.Format(Strings.PopupExitLineAddress, exitLine, Address);
    }

    private static Selection? ActiveSelection(ConnectionState connection) =>
        connection.StateCase switch
        {
            State.Connecting => connection.Connecting.Selection,
            State.Connected => connection.Connected.Selection,
            State.Reconnecting => connection.Reconnecting.Selection,
            State.Down => connection.Down.Selection,
            _ => null,
        };

    /// <summary>
    /// Off with always rules or kept services is the off state that uses the VPN; with apps on
    /// adapters of their own it is not idle either.
    /// </summary>
    private static HeroState Hero(State state, RuleCounts rules, uint kept, uint apps) =>
        state switch
        {
            State.Connecting => HeroState.Connecting,
            State.Connected => HeroState.Connected,
            State.Reconnecting => HeroState.Reconnecting,
            State.Down => HeroState.Down,
            _ => rules.Always > 0 || kept > 0 || apps > 0 ? HeroState.OffRules : HeroState.Off,
        };

    /// <summary>
    /// <paramref name="state"/> ("Off", "home is off") with the apps that have their own
    /// adapters, if they are named: "Off · 2 app adapters active".
    /// </summary>
    private static string OffText(string state, uint namedApps) =>
        namedApps == 0 ? state : string.Join(
            Strings.LineSeparator,
            state,
            Plural(namedApps, Strings.AppAdaptersActiveOne, Strings.AppAdaptersActiveMany));

    /// <summary>"2 apps have their own adapters.", the tooltip's last sentence while off.</summary>
    private static string? AppsSentence(uint namedApps) =>
        namedApps == 0 ? null : Names.Format(
            Strings.Sentence,
            Plural(namedApps, Strings.AppsHaveAdaptersOne, Strings.AppsHaveAdaptersMany));

    private static TrayMark Mark(HeroState hero) =>
        hero switch
        {
            HeroState.Connected => TrayMark.Connected,
            HeroState.Connecting or HeroState.Reconnecting => TrayMark.Connecting,
            HeroState.Down => TrayMark.Down,
            HeroState.OffRules => TrayMark.OffRules,
            _ => TrayMark.Off,
        };

    /// <summary>The title that names the selected hub; null where it says nothing of it.</summary>
    private static string? HubTitle(HeroState hero, string? hub) =>
        hub is null ? null : hero switch
        {
            HeroState.Connected => Names.Format(Strings.TitleConnectedTo, hub),
            HeroState.Off or HeroState.OffRules => Names.Format(Strings.HubNowOff, hub),
            _ => null,
        };

    private static string HeroTitle(
        HeroState hero,
        RuleCounts rules,
        uint kept,
        uint namedApps) =>
        hero switch
        {
            HeroState.OffRules when namedApps > 0 => OffText(Strings.TitleOff, namedApps),
            HeroState.OffRules when rules.Always == 0 => Plural(
                kept,
                Strings.TitleOffKeptOne,
                Strings.TitleOffKeptMany),
            HeroState.OffRules => Plural(
                rules.Always,
                Strings.TitleOffRulesOne,
                Strings.TitleOffRulesMany),
            HeroState.Connecting => Strings.TitleConnecting,
            HeroState.Connected => Strings.TitleConnected,
            HeroState.Reconnecting => Strings.TitleReconnecting,
            HeroState.Down => rules.Always > 0 ? Strings.TitleDownBypassed : Strings.TitleDown,
            _ => Strings.TitleOff,
        };

    private string HeroSubtitle(
        HeroState hero,
        ConnectionState connection,
        Profile? profile,
        RuleCounts rules,
        uint kept)
    {
        var name = profile is { } known ? Names.For(known) : "";
        return hero switch
        {
            HeroState.Off => Strings.SubtitleOff,
            // Only apps on adapters of their own keep it from being idle.
            HeroState.OffRules when kept == 0 && rules.Always == 0 => Strings.SubtitleOff,
            HeroState.OffRules when kept == 0 => Strings.SubtitleOffRules,
            HeroState.OffRules when rules.Always == 0 => Strings.SubtitleOffKept,
            HeroState.OffRules => Plural(
                kept,
                Strings.SubtitleOffRulesKeptOne,
                Strings.SubtitleOffRulesKeptMany),
            HeroState.Connecting => Names.Format(Strings.SubtitleProfile, name),
            HeroState.Connected => Names.Format(
                Strings.SubtitleConnected,
                name,
                When(connection.Connected.Since)),
            HeroState.Reconnecting => Names.Format(
                Strings.SubtitleReconnecting,
                name,
                When(connection.Reconnecting.Since)),
            _ => Names.Format(Strings.SubtitleDown, name, When(connection.Down.Since)),
        };
    }

    /// <summary>
    /// When the server last answered, while the agent reconnects because of a stale stream: a
    /// reconnect that names the stream, or a send-only stream older than
    /// <see cref="StaleStreamTime"/>. Null otherwise.
    /// </summary>
    private Timestamp? StaleSince(ConnectionState connection, HealthCheck? health)
    {
        if (connection.StateCase != State.Reconnecting)
        {
            return null;
        }
        var reconnecting = connection.Reconnecting;
        var stream = health?.Tunnel?.Stream;
        var sendOnly = stream?.StateCase == StreamHealth.StateOneofCase.SendOnly
            ? stream.SendOnly.Since
            : null;
        var stale = sendOnly is not null
            && _time.GetUtcNow() - sendOnly.ToDateTimeOffset() > StaleStreamTime;
        if (reconnecting.Cause == ReconnectCause.Stream || stale)
        {
            return sendOnly ?? reconnecting.Since;
        }
        return null;
    }

    /// <summary>A clock time for today, otherwise the day, in this device's time zone.</summary>
    private string When(Timestamp? at)
    {
        if (at is null)
        {
            return "";
        }
        var zone = _time.LocalTimeZone;
        var local = TimeZoneInfo.ConvertTime(at.ToDateTimeOffset(), zone);
        var today = TimeZoneInfo.ConvertTime(_time.GetUtcNow(), zone).Date;
        return local.Date == today
            ? local.ToString("t", _culture)
            : local.ToString("M", _culture);
    }

    private IReadOnlyList<RouteLine> RouteLines(
        HeroState hero,
        Routes routes,
        RuleCounts rules,
        uint kept,
        StatusHubs hubs)
    {
        if (hero == HeroState.Connecting)
        {
            return
            [
                new RouteLine(RoutePattern.Waiting, Strings.RouteStarting),
                .. HubLanLines(hubs, null),
            ];
        }
        RouteState? internet = routes.HasInternet ? routes.Internet : null;
        RouteState? always = routes.HasAlways && rules.Always > 0 ? routes.Always : null;
        RouteState? never = routes.HasNever && rules.Never > 0 ? routes.Never : null;
        // Always rules that go through the tunnel with everything else need no line of their
        // own, and never rules matter only while the internet goes through it.
        var showAlways = always is { } a
            && !(a == RouteState.Through && internet == RouteState.Through);
        var showNever = never is not null && internet == RouteState.Through;

        var lines = new List<RouteLine>();
        if (hubs.AreSeveral)
        {
            lines.AddRange(HubLanLines(hubs, routes.HasLan ? routes.Lan : null));
        }
        else if (routes.HasLan)
        {
            lines.Add(Line(Strings.SubjectLan, routes.Lan, lan: true));
        }
        // Kept services ride the tunnel by pin where the profile would not route them.
        if (kept > 0 && hero is HeroState.Off or HeroState.OffRules or HeroState.Connected)
        {
            var subject = Plural(kept, Strings.KeptServicesOne, Strings.KeptServicesMany);
            lines.Add(Line(subject, RouteState.Through, lan: true));
        }
        if (showAlways && always is { } alwaysRoute)
        {
            var subject = Plural(rules.Always, Strings.AlwaysRulesOne, Strings.AlwaysRulesMany);
            lines.Add(Line(subject, alwaysRoute, lan: false));
        }
        if (internet is { } internetRoute)
        {
            var subject = hero is HeroState.Off or HeroState.OffRules
                ? showAlways || kept > 0 || hubs.Others(HubState.Connected).Count > 0
                    ? Strings.SubjectEverythingElse
                    : Strings.SubjectEverything
                : Strings.SubjectInternet;
            lines.Add(internetRoute == RouteState.Through
                ? Line(subject, internetRoute, lan: false, hubs.Selected)
                : Line(subject, internetRoute, lan: false));
        }
        if (showNever && never is { } neverRoute)
        {
            var subject = Plural(rules.Never, Strings.NeverRulesOne, Strings.NeverRulesMany);
            lines.Add(Line(subject, neverRoute, lan: false));
        }
        return lines;
    }

    /// <summary>
    /// The LAN lines with several hubs: one for the LANs that get through,
    /// <paramref name="selected"/> being the selected hub's route, then one for each that waits
    /// or can't be reached.
    /// </summary>
    private List<RouteLine> HubLanLines(StatusHubs hubs, RouteState? selected)
    {
        var through = hubs.Others(HubState.Connected).ToList();
        var lines = new List<RouteLine>();
        if (selected == RouteState.Through)
        {
            through.Insert(0, hubs.Selected ?? "");
        }
        else if (selected is { } route)
        {
            lines.Add(Line(Strings.SubjectLan, route, lan: true, hubs.Selected));
        }
        lines.AddRange(hubs.Others(HubState.Connecting)
            .Concat(hubs.Others(HubState.Reconnecting))
            .Select(hub => Line(Strings.SubjectLan, RouteState.Waiting, lan: true, hub)));
        lines.AddRange(hubs.Others(HubState.Unreachable)
            .Select(hub => new RouteLine(
                RoutePattern.Unreachable,
                Names.Format(
                    Strings.RouteLine,
                    Strings.SubjectLan,
                    StatusHubs.CantBeReached([hub])))));
        if (through.Count > 0)
        {
            lines.Insert(0, new RouteLine(
                RoutePattern.Through,
                Names.Format(Strings.RouteLine, Strings.SubjectLan, Names.Join(through))));
        }
        return lines;
    }

    /// <summary>A route's line; <paramref name="hub"/> is named before how the route goes.</summary>
    private RouteLine Line(string subject, RouteState route, bool lan, string? hub = null)
    {
        var through = lan
            ? Strings.RouteThroughVpn
            : Names.Format(Strings.RouteThroughExit, ExitPhrase());
        var (pattern, phrase) = route switch
        {
            RouteState.Through => (RoutePattern.Through, through),
            RouteState.Waiting => (RoutePattern.Waiting, Strings.RouteWaiting),
            RouteState.Unreachable => (RoutePattern.Unreachable, Strings.RouteUnreachable),
            RouteState.Bypassed => (RoutePattern.Bypassed, Strings.RouteBypassed),
            _ => (RoutePattern.Direct, Strings.RouteDirect),
        };
        var how = hub is null ? phrase : Names.Format(Strings.RouteOnHub, hub, phrase);
        return new RouteLine(pattern, Names.Format(Strings.RouteLine, subject, how));
    }

    private string ExitPhrase() => Exit == Exit.Cdn ? Strings.RouteThroughCdn : Strings.ExitReality;

    private static string Summary(RuleCounts rules)
    {
        var always = rules.Always > 0 ? Names.Format(Strings.AlwaysViaVpn, rules.Always) : null;
        var never = rules.Never > 0 ? Names.Format(Strings.NeverViaVpn, rules.Never) : null;
        return (always, never) switch
        {
            (null, null) => Strings.NoRules,
            ({ } a, { } n) => Names.Format(Strings.RulesSummary, a, n),
            _ => always ?? never ?? Strings.NoRules,
        };
    }

    private string TrayState(
        HeroState hero,
        Profile? profile,
        bool away,
        string? hub,
        uint namedApps)
    {
        if (away)
        {
            return Strings.TrayUnreachable;
        }
        if (!HasProfile)
        {
            return Strings.TrayNotSetUp;
        }
        var name = profile is { } known ? Names.For(known) : "";
        if (hub is not null && hero != HeroState.Down)
        {
            return OffText(HubLine(hero, hub, name), namedApps);
        }
        return hero switch
        {
            HeroState.Connected => Names.Format(Strings.TrayConnected, name),
            HeroState.Connecting => Names.Format(Strings.TrayConnecting, name),
            HeroState.Reconnecting => Names.Format(Strings.TrayReconnecting, name),
            HeroState.Down => Strings.TrayDown,
            _ => OffText(Strings.TrayOff, namedApps),
        };
    }

    /// <summary>"home connected in Full", "home is off".</summary>
    private static string HubLine(HeroState hero, string hub, string profile) =>
        hero switch
        {
            HeroState.Connected => Names.Format(Strings.TrayHubConnected, hub, profile),
            HeroState.Connecting => Names.Format(Strings.TrayHubConnecting, hub, profile),
            HeroState.Reconnecting => Names.Format(Strings.TrayHubReconnecting, hub, profile),
            _ => Names.Format(Strings.HubNowOff, hub),
        };

    /// <summary>
    /// The tooltip with several hubs: the selected one, then the others in one sentence, which
    /// leaves no room for the rules. Null with one hub, or where the hubs change nothing: the
    /// VPN is down, or every hub is off, unless apps have adapters of their own then.
    /// </summary>
    private string? HubsTooltip(
        StatusHubs hubs,
        HeroState hero,
        ConnectionState connection,
        string profile,
        uint namedApps)
    {
        var connected = hubs.Others(HubState.Connected);
        var unreachable = hubs.Others(HubState.Unreachable);
        var off = hero is HeroState.Off or HeroState.OffRules;
        if (hubs.Selected is not { } hub || hero == HeroState.Down)
        {
            return null;
        }
        var line = HubLine(hero, hub, profile);
        if (off && connected.Count == 0 && unreachable.Count == 0)
        {
            return AppsSentence(namedApps) is { } apps
                ? $"{Names.Format(Strings.TooltipHub, ProductInfo.Name, line)} {apps}"
                : null;
        }
        var state = hero == HeroState.Connected && unreachable.Count == 0
            ? Names.Format(
                Strings.TooltipHubSince,
                ProductInfo.Name,
                line,
                When(connection.Connected.Since))
            : Names.Format(Strings.TooltipHub, ProductInfo.Name, line);
        var others = unreachable.Count > 0
            ? Names.Format(Strings.Sentence, StatusHubs.CantBeReached(unreachable))
            : off
                ? Names.Format(Strings.Sentence, StatusHubs.StayConnected(connected))
                : Names.Format(Strings.TooltipHubsConnected, hubs.Connected, hubs.Count);
        return $"{state} {others}";
    }

    /// <summary>
    /// <see cref="HubsTooltip"/> with the crash-loop sentence, the hubs' names cut as far as the
    /// text needs to fit.
    /// </summary>
    private string? FittedHubsTooltip(
        HeroState hero,
        ConnectionState connection,
        string profile,
        uint namedApps,
        bool crashLoop)
    {
        string? text = null;
        for (var length = HubText.MaxNameLength; length >= MinTooltipNameLength; length--)
        {
            text = HubsTooltip(
                new StatusHubs(_status?.Profiles ?? [], length),
                hero,
                connection,
                profile,
                namedApps);
            if (text is null)
            {
                return null;
            }
            text = crashLoop ? $"{text} {ProductText.CrashLoop}" : text;
            if (text.Length <= MaxTooltipLength)
            {
                return text;
            }
        }
        return text;
    }

    private string TooltipText(
        HeroState hero,
        ConnectionState connection,
        Profile? profile,
        RuleCounts rules,
        uint namedApps,
        bool away,
        bool crashLoop)
    {
        var product = ProductInfo.Name;
        if (away)
        {
            return Clip(Names.Format(Strings.TooltipUnreachable, product));
        }
        if (!HasProfile)
        {
            return Clip(Names.Format(Strings.TooltipNotSetUp, product));
        }
        var name = profile is { } known ? Names.For(known) : "";
        if (FittedHubsTooltip(hero, connection, name, namedApps, crashLoop) is { } hubsText)
        {
            return Clip(hubsText);
        }
        var (state, rulesText) = hero switch
        {
            HeroState.Connected => (
                Names.Format(
                    Strings.TooltipConnected,
                    product,
                    name,
                    When(connection.Connected.Since)),
                BothLists(rules)),
            HeroState.Connecting => (
                Names.Format(Strings.TooltipConnecting, product, name),
                BothLists(rules)),
            HeroState.Reconnecting => (
                Names.Format(Strings.TooltipReconnecting, product, name),
                BothLists(rules)),
            HeroState.Down => (
                Names.Format(Strings.TooltipDown, product),
                AlwaysOnly(rules, Strings.TooltipDownRulesOne, Strings.TooltipDownRulesMany)),
            _ => (
                Names.Format(Strings.TooltipOff, product),
                AlwaysOnly(rules, Strings.TooltipOffRulesOne, Strings.TooltipOffRulesMany)
                    ?? AppsSentence(namedApps)),
        };
        if (!crashLoop)
        {
            return Clip(rulesText is null ? state : $"{state} {rulesText}");
        }
        // A part that keeps stopping matters more than the rules: they go when both don't fit.
        var warned = $"{state} {ProductText.CrashLoop}";
        var full = rulesText is null ? warned : $"{warned} {rulesText}";
        return Clip(full.Length <= MaxTooltipLength ? full : warned);
    }

    /// <summary>The always rules' sentence while off or down; null without always rules.</summary>
    private static string? AlwaysOnly(RuleCounts rules, string one, string many) =>
        rules.Always > 0 ? Plural(rules.Always, one, many) : null;

    private static string? BothLists(RuleCounts rules)
    {
        var always = rules.Always > 0
            ? Plural(rules.Always, Strings.AlwaysRulesOne, Strings.AlwaysRulesMany)
            : null;
        var never = rules.Never > 0
            ? Plural(rules.Never, Strings.NeverRulesOne, Strings.NeverRulesMany)
            : null;
        var lists = (always, never) switch
        {
            (null, null) => null,
            ({ } a, { } n) => Names.Format(Strings.TooltipRulesPair, a, n),
            _ => always ?? never,
        };
        return lists is null ? null : Names.Format(Strings.TooltipRules, lists);
    }

    private static string Clip(string text) =>
        text.Length <= MaxTooltipLength ? text : text[..(MaxTooltipLength - 1)] + "…";

    private static string Plural(uint count, string one, string many) =>
        count == 1 ? one : Names.Format(many, count);
}
