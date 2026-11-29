using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AgentPipeTests
{
    private static string? NoEnvironment(string name) => null;

    [TestMethod]
    public void Default_is_the_fake_agent_until_m3_1()
    {
        Assert.AreEqual("groupn-fake-agent", AgentPipe.Resolve([], NoEnvironment));
    }

    [TestMethod]
    public void The_option_wins_over_the_environment()
    {
        var name = AgentPipe.Resolve(
            ["--agent-pipe", "from-args"],
            _ => "from-environment");
        Assert.AreEqual("from-args", name);
        Assert.AreEqual("from-environment", AgentPipe.Resolve([], _ => "from-environment"));
    }

    [TestMethod]
    public void A_full_pipe_path_is_reduced_to_its_name()
    {
        var name = AgentPipe.Resolve(["--agent-pipe", @"\\.\pipe\groupn-test"], NoEnvironment);
        Assert.AreEqual("groupn-test", name);
    }

    [TestMethod]
    public void An_option_without_a_value_falls_back()
    {
        Assert.AreEqual("groupn-fake-agent", AgentPipe.Resolve(["--agent-pipe"], NoEnvironment));
        Assert.AreEqual("groupn-fake-agent", AgentPipe.Resolve([], _ => "  "));
    }
}
