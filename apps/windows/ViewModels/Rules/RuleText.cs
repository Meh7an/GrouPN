using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;

namespace GrouPN.ViewModels.Rules;

/// <summary>A rule read from the add form, or why the text is not one.</summary>
/// <param name="Rule">The rule as the agent stores it; null when the text is not valid.</param>
/// <param name="Error">Why the text is not valid; null when it is.</param>
public readonly record struct ParsedRule(RoutingRule? Rule, string? Error);

/// <summary>
/// Reads rules the way the agent does (shared's <c>RoutingRule::parse</c>), so a form can say
/// what is wrong before anything is sent, and orders them the way the router decides
/// (overlay-core's <c>most_specific_first</c>): domains before addresses, a longer domain before
/// its parents, an exact domain before a suffix of the same name, a longer prefix first, and
/// ports last, fewer ports first.
/// </summary>
public static class RuleText
{
    /// <summary>How an application rule's value starts, as the agent and rules file take it.</summary>
    public const string AppPrefix = "app:";

    /// <summary>The longest application id the agent takes, in characters.</summary>
    public const int MaxAppIdLength = 1024;

    private const int MaxDomainLength = 253;
    private const int AddressBits = 32;

    /// <summary>
    /// Parses a domain, an IPv4 address, an IPv4 range or ports. <paramref name="match"/> applies
    /// to domains only. A /32 range is the address itself, as the agent stores it.
    /// </summary>
    public static ParsedRule Parse(string text, DomainMatch match)
    {
        var input = text.Trim();
        if (input.Length == 0)
        {
            return Invalid(Strings.RuleValueEmpty);
        }
        if (input.StartsWith(AppPrefix, StringComparison.Ordinal))
        {
            return ParseApp(input[AppPrefix.Length..]);
        }
        if (LooksLikePorts(input))
        {
            return TryPorts(input, out var ports)
                ? new ParsedRule(new RoutingRule { Port = ports.ToString() }, null)
                : Invalid(Names.Format(Strings.RulePortsInvalid, input));
        }
        if (input.Contains('/'))
        {
            return ParseRange(input);
        }
        if (LooksLikeAddress(input))
        {
            return TryAddress(input, out var address)
                ? new ParsedRule(new RoutingRule { Ip = FormatAddress(address) }, null)
                : Invalid(Names.Format(Strings.RuleAddressInvalid, input));
        }
        return ParseDomain(input, match);
    }

    /// <summary>Whether the text is an address, a range or ports rather than a domain.</summary>
    public static bool LooksLikeAddress(string text)
    {
        var input = text.Trim();
        return input.Contains('/')
            || (input.Length > 0 && input.All(c => char.IsAsciiDigit(c) || c is '.'));
    }

    /// <summary>
    /// Whether the text is written as ports, so that the form says what port rules cover.
    /// </summary>
    public static bool LooksLikePorts(string text)
    {
        var protocol = text.Trim().Split('/', 2);
        return protocol.Length == 2 && ProtocolNamed(protocol[0]) is not null;
    }

    /// <summary>The rule's value as the lists show it: a name, an address or a range.</summary>
    public static string Value(RoutingRule rule) =>
        rule.RuleCase switch
        {
            RoutingRule.RuleOneofCase.Domain => rule.Domain,
            RoutingRule.RuleOneofCase.DomainSuffix => rule.DomainSuffix,
            RoutingRule.RuleOneofCase.Ip => rule.Ip,
            RoutingRule.RuleOneofCase.Cidr => rule.Cidr,
            RoutingRule.RuleOneofCase.App => AppPrefix + rule.App.Id,
            RoutingRule.RuleOneofCase.Port => rule.Port,
            _ => "",
        };

    /// <summary>How the rule matches, as a row's line says it: "And subdomains".</summary>
    public static string Kind(RoutingRule rule) =>
        rule.RuleCase switch
        {
            RoutingRule.RuleOneofCase.Domain => Strings.RuleKindDomain,
            RoutingRule.RuleOneofCase.DomainSuffix => Strings.RuleKindSuffix,
            RoutingRule.RuleOneofCase.Ip => Strings.RuleKindAddress,
            RoutingRule.RuleOneofCase.App => Strings.RuleKindApp,
            RoutingRule.RuleOneofCase.Port => Strings.RuleKindPorts,
            _ => Strings.RuleKindRange,
        };

    /// <summary>The form's Match choice for a rule: exact for a domain-only rule.</summary>
    public static DomainMatch Match(RoutingRule rule) =>
        rule.RuleCase == RoutingRule.RuleOneofCase.Domain
            ? DomainMatch.Exact
            : DomainMatch.WithSubdomains;

    public static bool IsDomain(RoutingRule rule) =>
        rule.RuleCase is RoutingRule.RuleOneofCase.Domain
            or RoutingRule.RuleOneofCase.DomainSuffix;

    /// <summary>The list's name: "Always via VPN".</summary>
    public static string ListName(RuleList list) =>
        list == RuleList.Never ? Strings.ListNever : Strings.ListAlways;

    public static RuleList Other(RuleList list) =>
        list == RuleList.Never ? RuleList.Always : RuleList.Never;

    /// <summary>
    /// Both lists, most specific first; rules of equal rank keep the lists' order, always
    /// first, as the router walks them.
    /// </summary>
    public static IReadOnlyList<(RoutingRule Rule, RuleList List)> MostSpecificFirst(
        RuleLists lists) =>
        [
            .. lists.Always.Select(rule => (rule, RuleList.Always))
                .Concat(lists.Never.Select(rule => (rule, RuleList.Never)))
                // Applications decide before every domain and address rule.
                .OrderBy(entry => entry.rule.RuleCase == RoutingRule.RuleOneofCase.App ? 0 : 1)
                .ThenBy(entry => IsDomain(entry.rule) ? 0 : 1)
                .ThenByDescending(entry => Specificity(entry.rule)),
        ];

    /// <summary>
    /// Whether <paramref name="rule"/> wins over <paramref name="broader"/> where they overlap:
    /// it matches only inside what <paramref name="broader"/> matches, and is more specific.
    /// </summary>
    public static bool Overrides(RoutingRule rule, RoutingRule broader)
    {
        if (IsDomain(rule) != IsDomain(broader)
            || Specificity(rule) <= Specificity(broader))
        {
            return false;
        }
        if (IsDomain(rule))
        {
            // An exact rule matches one name, so nothing narrower sits inside it.
            if (broader.RuleCase != RoutingRule.RuleOneofCase.DomainSuffix)
            {
                return false;
            }
            var name = Value(rule);
            var parent = broader.DomainSuffix;
            return name == parent || name.EndsWith("." + parent, StringComparison.Ordinal);
        }
        if (TryPorts(rule.Port, out var ports) && TryPorts(broader.Port, out var wider))
        {
            return ports.Protocol == wider.Protocol
                && wider.First <= ports.First
                && ports.Last <= wider.Last;
        }
        return TryNetwork(rule, out var address, out _)
            && TryNetwork(broader, out var network, out var prefix)
            && (address & Mask(prefix)) == network;
    }

    private static int Specificity(RoutingRule rule) =>
        rule.RuleCase switch
        {
            RoutingRule.RuleOneofCase.Domain => (Labels(rule.Domain) * 2) + 1,
            RoutingRule.RuleOneofCase.DomainSuffix => Labels(rule.DomainSuffix) * 2,
            RoutingRule.RuleOneofCase.Cidr =>
                TryNetwork(rule, out _, out var prefix) ? prefix : 0,
            RoutingRule.RuleOneofCase.App => 0,
            // Ports decide after every address, fewer of them first.
            RoutingRule.RuleOneofCase.Port =>
                TryPorts(rule.Port, out var ports) ? ports.First - ports.Last - 1 : int.MinValue,
            _ => AddressBits,
        };

    /// <summary>The ports a rule names, both ends included.</summary>
    private readonly record struct PortRange(string Protocol, int First, int Last)
    {
        public override string ToString() =>
            First == Last
                ? string.Create(CultureInfo.InvariantCulture, $"{Protocol}/{First}")
                : string.Create(CultureInfo.InvariantCulture, $"{Protocol}/{First}-{Last}");
    }

    private static string? ProtocolNamed(string name) =>
        name.ToLowerInvariant() is "tcp" or "udp" ? name.ToLowerInvariant() : null;

    /// <summary>Reads "tcp/443" or "udp/50000-65535", as shared's <c>PortRule</c> does.</summary>
    private static bool TryPorts(string text, out PortRange ports)
    {
        ports = default;
        var parts = text.Split('/', 2);
        if (parts.Length != 2 || ProtocolNamed(parts[0]) is not { } protocol)
        {
            return false;
        }
        var ends = parts[1].Split('-', 2);
        if (!TryPort(ends[0], out var first) || !TryPort(ends[^1], out var last) || last < first)
        {
            return false;
        }
        ports = new PortRange(protocol, first, last);
        return true;
    }

    private static bool TryPort(string text, out ushort port) =>
        ushort.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out port)
        && port > 0;

    private static int Labels(string name) => name.Split('.').Length;

    private static bool TryNetwork(RoutingRule rule, out uint network, out int prefix)
    {
        prefix = AddressBits;
        if (rule.RuleCase == RoutingRule.RuleOneofCase.Ip)
        {
            return TryAddress(rule.Ip, out network);
        }
        network = 0;
        var parts = rule.Cidr.Split('/');
        return parts.Length == 2
            && TryAddress(parts[0], out network)
            && int.TryParse(parts[1], NumberStyles.None, CultureInfo.InvariantCulture, out prefix);
    }

    private static ParsedRule ParseRange(string input)
    {
        var slash = input.IndexOf('/');
        var prefixText = input[(slash + 1)..];
        var plainDecimal = prefixText.Length is 1 or 2
            && prefixText.All(char.IsAsciiDigit)
            && (prefixText == "0" || prefixText[0] != '0');
        if (!TryAddress(input[..slash], out var address) || !plainDecimal)
        {
            return Invalid(Names.Format(Strings.RuleRangeInvalid, input));
        }
        var prefix = int.Parse(prefixText, CultureInfo.InvariantCulture);
        if (prefix > AddressBits)
        {
            return Invalid(Names.Format(Strings.RuleRangeInvalid, input));
        }
        if (prefix == 0)
        {
            return Invalid(Strings.RuleZeroPrefix);
        }
        var network = address & Mask(prefix);
        if (network != address)
        {
            return Invalid(Names.Format(
                Strings.RuleHostBits,
                input,
                FormatRange(network, prefix)));
        }
        return prefix == AddressBits
            ? new ParsedRule(new RoutingRule { Ip = FormatAddress(address) }, null)
            : new ParsedRule(new RoutingRule { Cidr = FormatRange(network, prefix) }, null);
    }

    private static ParsedRule ParseDomain(string input, DomainMatch match)
    {
        if (DomainNames.Normalize(input) is not { } name)
        {
            return Invalid(DomainProblem(input));
        }
        var rule = match == DomainMatch.Exact
            ? new RoutingRule { Domain = name }
            : new RoutingRule { DomainSuffix = name };
        return new ParsedRule(rule, null);
    }

    /// <summary>Why <see cref="DomainNames.Normalize"/> refused a name, in the form's words.</summary>
    private static string DomainProblem(string input)
    {
        var name = input.TrimEnd('.');
        if (!name.All(char.IsAscii))
        {
            return Names.Format(Strings.RuleDomainNotAscii, input);
        }
        if (name.Length > MaxDomainLength)
        {
            return Names.Format(Strings.RuleDomainTooLong, input, MaxDomainLength);
        }
        return name.Length > 0 && name.Split('.')[^1].All(char.IsAsciiDigit)
            ? Names.Format(Strings.RuleDomainNumeric, input)
            : Names.Format(Strings.RuleDomainInvalid, input);
    }

    /// <summary>
    /// Reads four decimal numbers from 0 to 255 with no leading zeros, as Rust's
    /// <c>Ipv4Addr</c> does; .NET's own parser takes forms the agent refuses, such as "1".
    /// </summary>
    private static bool TryAddress(string text, out uint address)
    {
        address = 0;
        var parts = text.Split('.');
        if (parts.Length != 4)
        {
            return false;
        }
        foreach (var part in parts)
        {
            var valid = part.Length is >= 1 and <= 3
                && part.All(char.IsAsciiDigit)
                && (part == "0" || part[0] != '0');
            if (!valid || !TryDecimal(part, out var octet) || octet > byte.MaxValue)
            {
                return false;
            }
            address = (address << 8) | octet;
        }
        return true;
    }

    private static bool TryDecimal(string text, out uint value) =>
        uint.TryParse(text, NumberStyles.None, CultureInfo.InvariantCulture, out value);

    private static uint Mask(int prefix) =>
        prefix == 0 ? 0 : uint.MaxValue << (AddressBits - prefix);

    private static string FormatAddress(uint address) =>
        string.Join(
            '.',
            new[] { 24, 16, 8, 0 }.Select(shift =>
                ((address >> shift) & 0xFF).ToString(CultureInfo.InvariantCulture)));

    private static string FormatRange(uint network, int prefix) =>
        string.Create(CultureInfo.InvariantCulture, $"{FormatAddress(network)}/{prefix}");

    public static bool IsApp(RoutingRule rule) => rule.RuleCase == RoutingRule.RuleOneofCase.App;

    /// <summary>
    /// Whether two application ids name the same rule, as the agent compares them: without
    /// regard to case, and with "/" the same as "\".
    /// </summary>
    public static bool SameApp(string left, string right) =>
        string.Equals(
            left.Replace('/', '\\'),
            right.Replace('/', '\\'),
            StringComparison.OrdinalIgnoreCase);

    /// <summary>Whether <paramref name="rule"/> is the same rule as <paramref name="other"/>.</summary>
    public static bool SameRule(RoutingRule rule, RoutingRule other) =>
        IsApp(rule) && IsApp(other) ? SameApp(rule.App.Id, other.App.Id) : rule.Equals(other);

    /// <summary>The checks the agent makes on an application id.</summary>
    private static ParsedRule ParseApp(string id)
    {
        if (id.Length == 0 || id.Length > MaxAppIdLength)
        {
            return Invalid(Strings.RuleAppInvalid);
        }
        if (id.Any(char.IsControl) || char.IsWhiteSpace(id[0]) || char.IsWhiteSpace(id[^1]))
        {
            return Invalid(Strings.RuleAppInvalid);
        }
        return new ParsedRule(new RoutingRule { App = new AppRule { Id = id } }, null);
    }

    private static ParsedRule Invalid(string error) => new(null, error);
}
