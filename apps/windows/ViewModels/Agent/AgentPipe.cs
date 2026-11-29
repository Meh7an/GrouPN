namespace GrouPN.ViewModels.Agent;

/// <summary>Which named pipe the app finds the agent on.</summary>
public static class AgentPipe
{
    /// <summary>
    /// The pipe used when nothing else names one. It is the fake agent's until M3.1 sets the
    /// real agent's name here.
    /// </summary>
    public const string DefaultName = "groupn-fake-agent";

    /// <summary>The command-line option that names the pipe.</summary>
    public const string Option = "--agent-pipe";

    /// <summary>The environment variable that names the pipe.</summary>
    public const string EnvironmentVariable = "GROUPN_AGENT_PIPE";

    private const string PipePrefix = @"\\.\pipe\";

    /// <summary>
    /// Picks the pipe: <c>--agent-pipe NAME</c>, then <c>GROUPN_AGENT_PIPE</c>, then
    /// <see cref="DefaultName"/>. A full <c>\\.\pipe\NAME</c> path is accepted too.
    /// </summary>
    public static string Resolve(IReadOnlyList<string> args, Func<string, string?> environment)
    {
        var index = args.ToList().IndexOf(Option);
        var named = index >= 0 && index + 1 < args.Count
            ? args[index + 1]
            : environment(EnvironmentVariable);
        return string.IsNullOrWhiteSpace(named) ? DefaultName : Bare(named.Trim());
    }

    private static string Bare(string name) =>
        name.StartsWith(PipePrefix, StringComparison.OrdinalIgnoreCase)
            ? name[PipePrefix.Length..]
            : name;
}
