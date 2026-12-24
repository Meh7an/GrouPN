using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Lan;

namespace GrouPN.ViewModels.Settings;

/// <summary>How the Result row looks. Its icon and color always come with its words.</summary>
public enum UpdateTone
{
    /// <summary>Nothing to tell yet: no check and no install.</summary>
    None,
    /// <summary>Up to date or installed: a checkmark in the tunnel color.</summary>
    Good,
    /// <summary>An info mark in the text color.</summary>
    Info,
    /// <summary>Installing: a progress ring.</summary>
    Progress,
    /// <summary>Rolled back: a warning mark in amber.</summary>
    Warning,
    /// <summary>Refused: a warning mark in red.</summary>
    Refused,
}

/// <summary>The Result row: a sentence and how it looks.</summary>
public sealed record UpdateLine(string Text, UpdateTone Tone);

/// <summary>
/// The wording of the Updates group, from one clock and culture. The agent's own detail
/// sentence is never shown; each result has its words here. Pure, so the macOS and Linux apps
/// can port the same rules and tests.
/// </summary>
public sealed class UpdatesText(TimeProvider time, CultureInfo culture)
{
    private readonly LanText _lan = new(time, culture);

    /// <summary>"GrouPN 0.2.0", the version this device runs.</summary>
    public static string Installed(Updates updates) =>
        Names.Format(Strings.ProductVersion, ProductInfo.Name, updates.InstalledVersion);

    /// <summary>
    /// Under the installed version while the service that runs is older than this app, as after
    /// an update that replaced the app and not the service; empty otherwise.
    /// </summary>
    public static string OlderService(string service, string app) =>
        System.Version.TryParse(service, out var running)
        && System.Version.TryParse(app, out var own)
        && running < own
            ? Names.Format(Strings.UpdatesOlderService, ProductInfo.Name, service, app)
            : "";

    /// <summary>"12 min ago", or "Never" before the first check.</summary>
    public string LastChecked(Updates updates) =>
        updates.LastCheck?.At is { } at ? _lan.Ago(at) : Strings.UpdatesNever;

    /// <summary>
    /// The outcome the Result row tells: the last install when it ended after the last check
    /// (installed, rolled back or failed), otherwise the last check. Null before either.
    /// </summary>
    public static UpdateOutcome? Outcome(Updates updates)
    {
        var check = updates.LastCheck;
        if (updates.LastInstall is { } install && IsEnded(install.Result) && After(install, check))
        {
            return install;
        }
        return check;
    }

    /// <summary>
    /// What tells one outcome from another, so a change of result, release or time can be
    /// announced; null before any.
    /// </summary>
    public static string? Key(Updates updates) =>
        Outcome(updates) is { } outcome
            ? string.Create(
                CultureInfo.InvariantCulture,
                $"{outcome.Result}|{outcome.Version}|{outcome.At?.Seconds}|{outcome.At?.Nanos}")
            : null;

    public UpdateLine Result(Updates updates)
    {
        if (Outcome(updates) is not { } outcome)
        {
            return new UpdateLine("", UpdateTone.None);
        }
        var latest = updates.HasLatestVersion ? updates.LatestVersion : Version(outcome, "");
        return outcome.Result switch
        {
            UpdateResult.UpToDate => new UpdateLine(Strings.UpdateUpToDate, UpdateTone.Good),
            UpdateResult.Available => new UpdateLine(
                Names.Format(Strings.UpdateAvailable, ProductInfo.Name, latest),
                UpdateTone.Info),
            UpdateResult.Installing => new UpdateLine(
                Names.Format(Strings.UpdateInstalling, ProductInfo.Name, Version(outcome, latest)),
                UpdateTone.Progress),
            UpdateResult.Installed => new UpdateLine(
                Names.Format(
                    Strings.UpdateInstalled,
                    ProductInfo.Name,
                    Version(outcome, updates.InstalledVersion),
                    _lan.Ago(outcome.At)),
                UpdateTone.Good),
            UpdateResult.RolledBack => new UpdateLine(
                Names.Format(
                    Strings.UpdateRolledBack,
                    ProductInfo.Name,
                    Version(outcome, latest),
                    updates.InstalledVersion),
                UpdateTone.Warning),
            UpdateResult.Failed => new UpdateLine(
                ProductInfo.Fill(Strings.UpdateFailed),
                UpdateTone.Info),
            UpdateResult.Refused => new UpdateLine(
                ProductInfo.Fill(Strings.UpdateRefused),
                UpdateTone.Refused),
            UpdateResult.NoBuild => new UpdateLine(
                ProductInfo.Fill(Strings.UpdateNoBuild),
                UpdateTone.Info),
            _ => new UpdateLine("", UpdateTone.None),
        };
    }

    private static bool IsEnded(UpdateResult result) =>
        result is UpdateResult.Installed or UpdateResult.RolledBack or UpdateResult.Failed;

    private static bool After(UpdateOutcome install, UpdateOutcome? check) =>
        check?.At is not { } checkedAt
            || (install.At is { } at && at.CompareTo(checkedAt) > 0);

    private static string Version(UpdateOutcome outcome, string fallback) =>
        outcome.HasVersion ? outcome.Version : fallback;
}
