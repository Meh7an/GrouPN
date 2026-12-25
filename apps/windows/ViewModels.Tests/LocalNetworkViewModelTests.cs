using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Settings;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class LocalNetworkViewModelTests
{
    private const string Text =
        "Devices on the same network reach each other without the hub. The traffic stays encrypted.";

    private const string Pause =
        " Turning this off can pause traffic between them for a few seconds.";

    private readonly FakeGateway _gateway = new();

    private static AgentStatus Status(bool? on, params (string Hub, HubLanDirect Part)[] parts)
    {
        var status = SampleHubs.Three();
        if (on is { } value)
        {
            status.LanDirect = value;
        }
        foreach (var (hub, part) in parts)
        {
            SampleHubs.Of(status, hub).LanDirect = part;
        }
        return status;
    }

    private LocalNetworkViewModel Model(AgentStatus status)
    {
        var model = new LocalNetworkViewModel(_gateway);
        model.Apply(status);
        return model;
    }

    private static HubLanDirect Part(LanDirectOffer offer) => new() { Offer = offer };

    [TestMethod]
    public void Nothing_is_said_before_the_first_status()
    {
        var model = new LocalNetworkViewModel(_gateway);

        Assert.IsFalse(model.IsLoaded);
        Assert.IsFalse(model.NeedsNewerService);
        Assert.IsFalse(model.CanToggle);
    }

    [TestMethod]
    public async Task An_older_agent_has_no_switch()
    {
        var model = Model(Status(null));

        await model.SetAsync(true);

        Assert.IsTrue(model.NeedsNewerService);
        Assert.IsFalse(model.IsLoaded);
        Assert.IsEmpty(_gateway.LanDirectSet);
        Assert.AreEqual(
            "Using the local network needs a newer GrouPN service.",
            ProductText.LocalNetworkNeedsNewerService);
    }

    [TestMethod]
    public void The_pause_is_named_only_while_it_is_on()
    {
        Assert.AreEqual(Text + Pause, Model(Status(true)).Note);
        Assert.AreEqual(Text, Model(Status(false)).Note);
    }

    [TestMethod]
    public void Each_hub_that_does_not_take_part_has_a_line_while_it_is_on()
    {
        (string, HubLanDirect)[] parts =
        [
            (SampleHubs.Office, Part(LanDirectOffer.TooOld)),
            (SampleHubs.Home, Part(LanDirectOffer.TurnedOff)),
            (SampleHubs.Lab, Part(LanDirectOffer.Offered)),
        ];

        var model = Model(SampleHubs.Selecting(Status(true, parts), SampleHubs.Office));

        CollectionAssert.AreEqual(
            new[]
            {
                new LocalNetworkNote(
                    "home has this turned off",
                    "Its devices reach each other through home."),
                new LocalNetworkNote(
                    "office needs a newer version",
                    "Until then its devices reach each other through office."),
            },
            model.Notes.ToList());
        Assert.AreEqual(
            Text + Pause
                + " home has this turned off. Its devices reach each other through home."
                + " office needs a newer version."
                + " Until then its devices reach each other through office.",
            model.Description);
        Assert.IsEmpty(Model(Status(false, parts)).Notes);
    }

    [TestMethod]
    public void What_stops_this_device_is_said_once_for_every_hub()
    {
        var blocked = new HubLanDirect { Offer = LanDirectOffer.Offered, Problem = "Because." };

        var model = Model(Status(true, (SampleHubs.Home, blocked), (SampleHubs.Office, blocked)));

        CollectionAssert.AreEqual(
            new[] { new LocalNetworkNote("This device can't use the local network now", "Because.") },
            model.Notes.ToList());
    }

    [TestMethod]
    public async Task The_switch_asks_the_agent_once_and_holds_against_a_status_on_its_way()
    {
        var answer = new TaskCompletionSource<SetLanDirectResponse>();
        _gateway.LanDirectReply = () => answer.Task;
        var model = Model(Status(true));

        await model.SetAsync(true);
        Assert.IsEmpty(_gateway.LanDirectSet);
        var change = model.SetAsync(false);
        model.Apply(Status(true));

        Assert.IsFalse(model.IsOn);
        Assert.IsFalse(model.CanToggle);
        answer.SetResult(new SetLanDirectResponse { Done = new Done() });
        await change;
        CollectionAssert.AreEqual(new[] { false }, _gateway.LanDirectSet);
        Assert.IsFalse(model.IsOn);
        Assert.IsTrue(model.CanToggle);
        Assert.IsFalse(model.HasError);
    }

    [TestMethod]
    public async Task A_change_that_fails_puts_the_switch_back_and_says_why()
    {
        _gateway.LanDirectReply = () =>
            Task.FromException<SetLanDirectResponse>(new AgentUnavailableException("no agent", null));
        var model = Model(Status(true));

        await model.SetAsync(false);

        Assert.IsTrue(model.IsOn);
        Assert.IsTrue(model.HasError);
        model.Close();
        Assert.IsFalse(model.HasError);
    }
}
