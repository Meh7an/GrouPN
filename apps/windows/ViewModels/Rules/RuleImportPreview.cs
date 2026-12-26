using System.Globalization;
using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>
/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
/// </summary>
public sealed class RuleImportPreview
{
    /// <param name="hasAppAdapters">Some app here has adapters of its own already.</param>
    internal RuleImportPreview(
        string fileName,
        byte[] content,
        RuleImport report,
        bool hasAppAdapters)
    {
        Content = content;
        var counts = report.Added ?? new RuleCounts();
        var added = counts.Always + counts.Never;
        var adapters = AdaptersText(report);
        CanImport = added > 0 || adapters is not null;
        Title = Names.Format(Strings.ImportRulesTitle, fileName);
        Summary = AddedText(counts)
            ?? (adapters is null ? Strings.ImportNothingNew : Strings.ImportNoNewRules);
        Adapters = adapters is null
            ? null
            : Names.Format(
                Strings.ImportAdaptersSet,
                char.ToUpper(adapters[0], CultureInfo.CurrentCulture) + adapters[1..],
                Strings.ImportAdapterWaits);
        HasWarning = report.ExceptionsApplied > 0 && !hasAppAdapters;
        var skipped = report.Skipped.Count;
        SkippedSummary = skipped switch
        {
            0 => null,
            1 => Strings.ImportSkippedOne,
            _ => Names.Format(Strings.ImportSkippedMany, skipped),
        };
        SkippedLines = [.. report.Skipped.Select(Line)];
        ImportLabel = added switch
        {
            0 when adapters is not null => Strings.ImportAdapters,
            1 => Strings.ImportRulesOne,
            _ => Names.Format(Strings.ImportRulesMany, added),
        };
    }

    /// <summary>The file as read, sent again for the import itself.</summary>
    internal byte[] Content { get; }

    /// <summary>Whether the file changes anything here.</summary>
    public bool CanImport { get; }

    /// <summary>"Import rules from rules.txt?"</summary>
    public string Title { get; }

    /// <summary>"9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."</summary>
    public string Summary { get; }

    /// <summary>"The adapters of 2 apps will be set. …"; null when the file sets none.</summary>
    public string? Adapters { get; }

    public bool HasAdapters => Adapters is not null;

    /// <summary>
    /// The file brings the first apps with adapters of their own, which changes what the agent
    /// does with all of the device's traffic.
    /// </summary>
    public bool HasWarning { get; }

    public static string Warning => ProductInfo.Fill(Strings.AppAdaptersWarning);

    /// <summary>"3 lines are skipped."; null when none is.</summary>
    public string? SkippedSummary { get; }

    public bool HasSkipped => SkippedSummary is not null;

    /// <summary>"Line 7: 300.1.1.1, not a valid address", one per skipped line.</summary>
    public IReadOnlyList<string> SkippedLines { get; }

    /// <summary>"Import 9 rules", or "Import adapters" for a file that holds only those.</summary>
    public string ImportLabel { get; }

    /// <summary>
    /// What the view says after the import: "Added 3 rules. Set the adapters of 2 apps."
    /// </summary>
    internal static string Notice(RuleImport report)
    {
        var added = (report.Added?.Always ?? 0) + (report.Added?.Never ?? 0);
        var adapters = AdaptersText(report);
        var rules = added switch
        {
            0 when adapters is not null => null,
            1 => Strings.RulesImportedOne,
            _ => Names.Format(Strings.RulesImportedMany, added),
        };
        var set = adapters is null ? null : Names.Format(Strings.ImportedAdapters, adapters);
        return string.Join(" ", new[] { rules, set }.Where(part => part is not null));
    }

    /// <summary>The short reason a rules-file line is skipped, as the preview lists it.</summary>
    public static string Reason(SkippedLine skipped) =>
        skipped.ReasonCase == SkippedLine.ReasonOneofCase.AlreadyIn
            ? Names.Format(Strings.SkipAlreadyIn, RuleText.ListName(skipped.AlreadyIn))
            : Names.ProblemWith(skipped.Invalid ?? new ValidationError());

    private static string Line(SkippedLine skipped) =>
        Names.Format(Strings.ImportSkippedLine, skipped.Line, skipped.Text, Reason(skipped));

    /// <summary>
    /// "rules for 2 adapters and the adapters of 1 app"; null when the file sets neither.
    /// </summary>
    private static string? AdaptersText(RuleImport report)
    {
        var parts = new List<string>();
        if (report.AdaptersApplied > 0)
        {
            parts.Add(report.AdaptersApplied == 1
                ? Strings.ImportAdapterRulesOne
                : Names.Format(Strings.ImportAdapterRulesMany, report.AdaptersApplied));
        }
        if (report.ExceptionsApplied > 0)
        {
            parts.Add(report.ExceptionsApplied == 1
                ? Strings.ImportAppAdaptersOne
                : Names.Format(Strings.ImportAppAdaptersMany, report.ExceptionsApplied));
        }
        return parts.Count == 0 ? null : Names.Join(parts);
    }

    /// <summary>What the file adds to the lists; null when it adds nothing.</summary>
    private static string? AddedText(RuleCounts added)
    {
        var total = added.Always + added.Never;
        if (total == 0)
        {
            return null;
        }
        var subject = total == 1
            ? Strings.ImportNewOne
            : Names.Format(Strings.ImportNewMany, total);
        if (added.Always > 0 && added.Never > 0)
        {
            return Names.Format(Strings.ImportAddedBoth, subject, added.Always, added.Never);
        }
        var list = added.Never > 0 ? RuleList.Never : RuleList.Always;
        return Names.Format(Strings.ImportAddedOne, subject, RuleText.ListName(list));
    }
}
