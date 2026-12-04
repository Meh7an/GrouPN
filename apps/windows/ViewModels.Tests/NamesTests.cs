using GrouPN.Agent.V1;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class NamesTests
{
    private static Error PortInUse(string by) =>
        new()
        {
            Agent = new AgentError
            {
                PortInUse = new AgentError.Types.PortInUse { Port = 51821, By = by },
            },
        };

    [TestMethod]
    public void Port_in_use_names_the_program_holding_it()
    {
        var text = Names.For(PortInUse("wgframe.exe"));
        StringAssert.Contains(text, "wgframe.exe");
        StringAssert.Contains(text, "51821");
    }

    [TestMethod]
    public void Port_in_use_by_an_unknown_program_still_names_the_port()
    {
        var text = Names.For(PortInUse(""));
        StringAssert.Contains(text, "Another program");
        StringAssert.Contains(text, "51821");
    }
}
