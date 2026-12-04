using GrouPN.ViewModels.Agent;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AgentPipeTests
{
    private const string Service = @"ProtectedPrefix\Administrators\GrouPN\agent";

    private static string? NoEnvironment(string name) => null;

    [TestMethod]
    public void Default_is_the_agent_service()
    {
        Assert.AreEqual(Service, AgentPipe.Resolve([], NoEnvironment));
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
    public void The_fake_agent_is_reached_by_its_name()
    {
        var name = AgentPipe.Resolve(["--agent-pipe", AgentPipe.FakeAgentName], NoEnvironment);
        Assert.AreEqual("groupn-fake-agent", name);
    }

    [TestMethod]
    public void A_full_pipe_path_is_reduced_to_its_name()
    {
        var name = AgentPipe.Resolve(["--agent-pipe", @"\\.\pipe\groupn-test"], NoEnvironment);
        Assert.AreEqual("groupn-test", name);
        var service = AgentPipe.Resolve(["--agent-pipe", @"\\.\pipe\" + Service], NoEnvironment);
        Assert.AreEqual(Service, service);
    }

    [TestMethod]
    public void An_option_without_a_value_falls_back()
    {
        Assert.AreEqual(Service, AgentPipe.Resolve(["--agent-pipe"], NoEnvironment));
        Assert.AreEqual(Service, AgentPipe.Resolve([], _ => "  "));
    }
}
