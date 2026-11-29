namespace GrouPN.ViewModels.Status;

/// <summary>The status hero's look, one per state the design draws.</summary>
public enum HeroState
{
    Off,
    /// <summary>Off, with always rules still using the VPN.</summary>
    OffRules,
    Connecting,
    Connected,
    Reconnecting,
    Down,
}

/// <summary>What the hero control does; its label and glyph follow.</summary>
public enum HeroAction
{
    Connect,
    Disconnect,
    /// <summary>Stops a connect in progress (the ✕ glyph).</summary>
    Cancel,
}

/// <summary>A route line's pattern: what each kind of traffic does now.</summary>
public enum RoutePattern
{
    /// <summary>Solid, in the tunnel color.</summary>
    Through,
    /// <summary>Dashed, grey.</summary>
    Direct,
    /// <summary>Dotted, grey.</summary>
    Waiting,
    /// <summary>Dotted, red.</summary>
    Unreachable,
    /// <summary>Dashed, amber, with a square end.</summary>
    Bypassed,
}

/// <summary>The tray mark's five drawn states.</summary>
public enum TrayMark
{
    Off,
    OffRules,
    Connecting,
    Connected,
    Down,
}

/// <summary>One line of the route figure.</summary>
public sealed record RouteLine(RoutePattern Pattern, string Label);
