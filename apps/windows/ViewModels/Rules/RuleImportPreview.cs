using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Rules;

/// <summary>
/// The import preview (design/screens/ScreenRules.dc.html): what a rules file would add, from
/// the agent's dry run, and each line it would skip with the reason.
/// </summary>
public sealed class RuleImportPreview
{
    internal RuleImportPreview(string fileName, byte[] content, RuleImport report)
    {
        Content = content;
        var added = report.Added ?? new RuleCounts();
        Added = added.Always + added.Never;
        Title = Names.Format(Strings.ImportRulesTitle, fileName);
        Summary = AddedText(added);
        var skipped = report.Skipped.Count;
        SkippedSummary = skipped switch
        {
            0 => null,
            1 => Strings.ImportSkippedOne,
            _ => Names.Format(Strings.ImportSkippedMany, skipped),
        };
        SkippedLines = [.. report.Skipped.Select(Line)];
        ImportLabel = Added == 1
            ? Strings.ImportRulesOne
            : Names.Format(Strings.ImportRulesMany, Added);
    }

    /// <summary>The file as read, sent again for the import itself.</summary>
    internal byte[] Content { get; }

    /// <summary>How many rules the import adds; nothing to import when 0.</summary>
    public uint Added { get; }

    public bool CanImport => Added > 0;

    /// <summary>"Import rules from rules.txt?"</summary>
    public string Title { get; }

    /// <summary>"9 new rules will be added: 6 to Always via VPN, 3 to Never via VPN."</summary>
    public string Summary { get; }

    /// <summary>"3 lines are skipped."; null when none is.</summary>
    public string? SkippedSummary { get; }

    public bool HasSkipped => SkippedSummary is not null;

    /// <summary>"Line 7: 300.1.1.1, not a valid address", one per skipped line.</summary>
    public IReadOnlyList<string> SkippedLines { get; }

    /// <summary>"Import 9 rules".</summary>
    public string ImportLabel { get; }

    /// <summary>The short reason a rules-file line is skipped, as the preview lists it.</summary>
    public static string Reason(SkippedLine skipped) =>
        skipped.ReasonCase == SkippedLine.ReasonOneofCase.AlreadyIn
            ? Names.Format(Strings.SkipAlreadyIn, RuleText.ListName(skipped.AlreadyIn))
            : Names.ProblemWith(skipped.Invalid ?? new ValidationError());

    private static string Line(SkippedLine skipped) =>
        Names.Format(Strings.ImportSkippedLine, skipped.Line, skipped.Text, Reason(skipped));

    private static string AddedText(RuleCounts added)
    {
        var total = added.Always + added.Never;
        if (total == 0)
        {
            return Strings.ImportNothingNew;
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
