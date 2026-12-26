using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Network;

/// <summary>Status's Network row, read from the agent's adapters.</summary>
/// <param name="Name">The adapter that carries the tunnel, else the one for direct traffic.</param>
/// <param name="Detail">"Carries the tunnel and direct traffic".</param>
/// <param name="Warning">"Ethernet is preferred, but the server did not answer through it".</param>
/// <param name="IsDown">No adapter can carry anything: the row reads as an error.</param>
/// <param name="Enforcement">How far the rules apply here; null where they apply exactly.</param>
public sealed record NetworkSummary(
    string Name,
    string Detail,
    string? Warning,
    bool IsDown,
    string? Enforcement);

/// <summary>
/// The wording of adapters, their rules and why one is skipped. Pure, so the macOS and Linux
/// apps can port the same rules and tests.
/// </summary>
public static class AdapterText
{
    /// <summary>The Network row; null while the agent lists no adapter, which hides it.</summary>
    public static NetworkSummary? Summarize(
        IReadOnlyList<AdapterStatus> adapters,
        AdapterEnforcement enforcement)
    {
        if (adapters.Count == 0)
        {
            return null;
        }
        var tunnel = adapters.FirstOrDefault(adapter => adapter.CarriesTunnel);
        var direct = adapters.FirstOrDefault(adapter => adapter.CarriesDirect);
        var line = StatusEnforcement(enforcement);
        if (tunnel is null && direct is null)
        {
            var ready = adapters.FirstOrDefault(adapter =>
                adapter.Present && adapter.Usable && !adapter.HasSkipped);
            return ready is null
                ? new NetworkSummary(Strings.NetworkNone, "", null, true, line)
                : new NetworkSummary(NameOf(ready), Strings.NetworkReady, null, false, line);
        }
        var carrier = tunnel ?? direct!;
        var detail = (tunnel, direct) switch
        {
            ({ } t, { } d) when t.Id == d.Id => Strings.NetworkCarriesBoth,
            ({ } t, { } d) => Names.Format(Strings.NetworkSplit, NameOf(t), NameOf(d)),
            ({ }, null) => Strings.NetworkCarriesTunnel,
            _ => Strings.NetworkCarriesDirect,
        };
        return new NetworkSummary(NameOf(carrier), detail, Warning(adapters), false, line);
    }

    /// <summary>
    /// The first preferred adapter when it is skipped and does not carry the tunnel, with why;
    /// null when the adapter GrouPN prefers is the one in use.
    /// </summary>
    public static string? Warning(IReadOnlyList<AdapterStatus> adapters)
    {
        var preferred = adapters.FirstOrDefault(adapter =>
            adapter.Present && adapter.Rule?.Kind == AdapterRuleKind.Prefer);
        if (preferred is null || preferred.CarriesTunnel || !preferred.HasSkipped)
        {
            return null;
        }
        var why = preferred.Skipped switch
        {
            AdapterSkip.Failing => Strings.PreferredFailing,
            AdapterSkip.LinkDown => Strings.PreferredLinkDown,
            AdapterSkip.NoAddress => Strings.PreferredNoAddress,
            AdapterSkip.NoDefaultRoute => Strings.PreferredNoRoute,
            _ => Strings.PreferredUnusable,
        };
        return Names.Format(Strings.NetworkPreferredSkipped, NameOf(preferred), why);
    }

    /// <summary>The Network row's last line; null where the rules apply exactly.</summary>
    public static string? StatusEnforcement(AdapterEnforcement enforcement) =>
        enforcement switch
        {
            AdapterEnforcement.Exact => null,
            AdapterEnforcement.BestEffort => Strings.AdapterRulesBestEffortShort,
            _ => Strings.AdapterRulesNotYetShort,
        };

    /// <summary>The adapters page's note on how far the rules apply here.</summary>
    public static string PageEnforcement(AdapterEnforcement enforcement) =>
        enforcement switch
        {
            AdapterEnforcement.Exact => ProductInfo.Fill(Strings.AdapterRulesExact),
            AdapterEnforcement.BestEffort => ProductInfo.Fill(Strings.AdapterRulesBestEffort),
            _ => Strings.AdapterRulesNotYet,
        };

    /// <summary>The adapter's name; one a rule names that is not here has only its id.</summary>
    public static string NameOf(AdapterStatus adapter) =>
        string.IsNullOrEmpty(adapter.Name) ? adapter.Id : adapter.Name;

    /// <summary>
    /// An adapter a rule names that is not here and has no name: its row reads "Adapter not on
    /// this device", so a screen reader does not spell its id.
    /// </summary>
    public static bool IsNameless(AdapterStatus adapter) =>
        !adapter.Present && string.IsNullOrEmpty(adapter.Name);

    public static AdapterRuleKind KindOf(AdapterStatus adapter) =>
        adapter.Rule?.Kind is AdapterRuleKind.Prefer or AdapterRuleKind.Never
            ? adapter.Rule.Kind
            : AdapterRuleKind.Automatic;

    /// <summary>"Preferred, 1st", "Automatic" or "Never"; the place counts from 1.</summary>
    public static string RuleLine(AdapterRuleKind kind, int place) =>
        kind switch
        {
            AdapterRuleKind.Prefer =>
                Names.Format(Strings.AdapterPreferredPlace, Ordinal(place)),
            AdapterRuleKind.Never => Strings.AdapterNever,
            _ => Strings.AdapterAutomatic,
        };

    /// <summary>"In use: tunnel and direct traffic", "Ready", "Skipped: …", "Not connected now".</summary>
    public static string StateLine(AdapterStatus adapter)
    {
        if (!adapter.Present)
        {
            return Strings.AdapterAbsent;
        }
        if (adapter.CarriesTunnel || adapter.CarriesDirect)
        {
            return adapter.CarriesTunnel && adapter.CarriesDirect ? Strings.AdapterInUseBoth
                : adapter.CarriesTunnel ? Strings.AdapterInUseTunnel
                : Strings.AdapterInUseDirect;
        }
        return adapter.HasSkipped ? SkipLine(adapter.Skipped) : Strings.AdapterReady;
    }

    public static string SkipLine(AdapterSkip skip) =>
        skip switch
        {
            AdapterSkip.LinkDown => Strings.SkippedLinkDown,
            AdapterSkip.NoAddress => Strings.SkippedNoAddress,
            AdapterSkip.NoDefaultRoute => Strings.SkippedNoRoute,
            AdapterSkip.Loopback => Strings.SkippedLoopback,
            AdapterSkip.GroupnTunnel => ProductInfo.Fill(Strings.SkippedOwnTunnel),
            AdapterSkip.Tailscale => Strings.SkippedTailscale,
            AdapterSkip.Vpn => Strings.SkippedVpn,
            AdapterSkip.Virtual => Strings.SkippedVirtual,
            AdapterSkip.Never => Strings.SkippedNever,
            AdapterSkip.Failing => Strings.SkippedFailing,
            _ => Strings.SkippedOther,
        };

    /// <summary>
    /// Why an app's new connections do not leave by <paramref name="adapter"/>; null while they
    /// may.
    /// </summary>
    internal static string? Reason(PreferredAdapter adapter, string name)
    {
        if (!adapter.Present)
        {
            return name == Strings.AppAdapterNotHere
                ? Strings.AppAdapterMissing
                : Names.Format(Strings.AppAdapterIsAbsent, name);
        }
        if (!adapter.HasSkipped)
        {
            return null;
        }
        return Names.Format(
            adapter.Skipped switch
            {
                AdapterSkip.LinkDown => Strings.AppAdapterIsDown,
                AdapterSkip.NoAddress => Strings.AppAdapterHasNoAddress,
                AdapterSkip.NoDefaultRoute => Strings.AppAdapterHasNoRoute,
                AdapterSkip.Failing => Strings.AppAdapterIsFailing,
                _ => Strings.AppAdapterIsUnusable,
            },
            name);
    }

    /// <summary>
    /// What an adapter does now, as the dialog for an app's own adapters says it. A rule that
    /// keeps everything else off it does not keep an app off it.
    /// </summary>
    internal static string ChoiceState(AdapterStatus adapter)
    {
        if (!adapter.Present)
        {
            return Strings.AdapterAbsent;
        }
        if (adapter.Usable && KindOf(adapter) == AdapterRuleKind.Never)
        {
            return Strings.AppAdapterNever;
        }
        return !adapter.HasSkipped ? StateLine(adapter) : adapter.Skipped switch
        {
            AdapterSkip.LinkDown => Strings.AppAdapterLinkDown,
            AdapterSkip.NoAddress => Strings.AppAdapterNoAddress,
            AdapterSkip.NoDefaultRoute => Strings.AppAdapterNoRoute,
            AdapterSkip.Tailscale or AdapterSkip.Vpn => Strings.AppAdapterVpn,
            AdapterSkip.Virtual => Strings.AppAdapterVirtual,
            AdapterSkip.Failing => Strings.SkippedFailing,
            _ => Strings.AppAdapterUnusable,
        };
    }

    /// <summary>
    /// How many apps the agent holds to adapters of their own: none without a profile, which
    /// every rule needs, and none where it does not enforce them.
    /// </summary>
    internal static uint ActiveApps(AgentStatus status)
    {
        var findsApps =
            status.AppRules?.Enforcement is AppEnforcement.Exact or AppEnforcement.BestEffort;
        var bindsAdapters =
            status.AdapterEnforcement is AdapterEnforcement.Exact or AdapterEnforcement.BestEffort;
        return status.Selection is not null && findsApps && bindsAdapters
            ? (uint)status.AdapterExceptions.Count(entry => !entry.NotEnforceable)
            : 0;
    }

    /// <summary>"1st", "2nd", "3rd", "4th", "11th", "21st".</summary>
    public static string Ordinal(int place)
    {
        var teen = place % 100 is >= 11 and <= 13;
        var format = (place % 10) switch
        {
            1 when !teen => Strings.OrdinalSt,
            2 when !teen => Strings.OrdinalNd,
            3 when !teen => Strings.OrdinalRd,
            _ => Strings.OrdinalTh,
        };
        return Names.Format(format, place);
    }
}
