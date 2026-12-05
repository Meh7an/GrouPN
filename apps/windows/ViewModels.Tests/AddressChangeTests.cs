using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AddressChangeTests
{
    private readonly FakeGateway _gateway = new();

    private StatusViewModel Status(AgentStatus status)
    {
        var model = new StatusViewModel(
            _gateway,
            new FakeClipboard(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            new ManualDelay().Wait);
        model.Apply(status);
        return model;
    }

    private AddressChange Change() => new(_gateway, "10.66.0.21");

    [TestMethod]
    public void The_change_is_offered_only_while_connected_in_lan_or_full()
    {
        var connected = Status(Statuses.Connected());
        Assert.IsTrue(connected.CanChangeAddress);
        Assert.AreEqual("Change my address…", connected.ChangeAddressLabel);
        Assert.IsNotNull(connected.CreateAddressChange());

        var lan = Status(Statuses.Selecting(Statuses.Connected(), Profile.Lan, Exit.Reality));
        Assert.IsTrue(lan.CanChangeAddress);

        var internet = Status(
            Statuses.Selecting(Statuses.Connected(), Profile.Internet, Exit.Reality));
        Assert.IsFalse(internet.CanChangeAddress);
        Assert.AreEqual(
            "Change my address (not in the Internet profile)",
            internet.ChangeAddressLabel);
        Assert.IsNull(internet.CreateAddressChange());

        var notUp = new[]
        {
            Statuses.Off(),
            Statuses.Connecting(),
            Statuses.Reconnecting(),
            Statuses.Down(),
        };
        foreach (var status in notUp)
        {
            var model = Status(status);
            Assert.IsFalse(model.CanChangeAddress);
            Assert.AreEqual("Change my address (once the tunnel is up)", model.ChangeAddressLabel);
        }

        connected.SetUnreachable();
        Assert.IsFalse(connected.CanChangeAddress);
    }

    [TestMethod]
    public void The_dialog_shows_the_prefix_and_the_current_address()
    {
        var change = Change();

        Assert.AreEqual("10.66.0.", change.Prefix);
        Assert.AreEqual(
            "Now 10.66.0.21. Peers reach this device at the new address within a minute.",
            change.Intro);
        Assert.IsFalse(change.CanChange);
        Assert.IsFalse(change.HasFieldError);
    }

    [TestMethod]
    public void A_number_outside_the_pool_or_the_current_one_cannot_be_sent()
    {
        var change = Change();

        foreach (var input in new[] { "1", "255", "0", "abc", "2.5", "-3", "99999999999" })
        {
            change.Input = input;
            Assert.AreEqual("Enter a number from 2 to 254.", change.FieldError, input);
            Assert.IsFalse(change.CanChange, input);
        }

        change.Input = "21";
        Assert.AreEqual(
            "This device has 10.66.0.21 now. Pick another address.",
            change.FieldError);
        Assert.IsFalse(change.CanChange);

        change.Input = " 30 ";
        Assert.IsNull(change.FieldError);
        Assert.AreEqual(30u, change.Host);
        Assert.IsTrue(change.CanChange);

        change.Input = "";
        Assert.IsNull(change.FieldError);
        Assert.IsFalse(change.CanChange);
    }

    [TestMethod]
    public async Task The_free_addresses_are_suggested_as_typed()
    {
        var change = Change();

        await change.LoadAsync();

        CollectionAssert.AreEqual(new[] { "2", "3", "30", "31" }, change.Suggestions.ToList());
        change.Input = "3";
        CollectionAssert.AreEqual(new[] { "30", "31" }, change.Suggestions.ToList());
        change.Input = "30";
        Assert.AreEqual(0, change.Suggestions.Count);
        Assert.IsFalse(change.HasError);
    }

    [TestMethod]
    public async Task An_empty_pool_or_a_failed_read_says_so_and_typing_still_works()
    {
        _gateway.FreeReply = () =>
            Task.FromResult(new ListFreeAddressesResponse { Free = Device.Free() });
        var change = Change();
        await change.LoadAsync();
        Assert.AreEqual("No free address is left. Ask an admin to free one.", change.Error);

        _gateway.FreeReply = () => Task.FromResult(new ListFreeAddressesResponse
        {
            Error = Bundles.AgentError(new AgentError
            {
                ServerUnreachable = new AgentError.Types.ServerUnreachable(),
            }),
        });
        change = Change();
        await change.LoadAsync();
        Assert.IsTrue(change.HasError);
        change.Input = "40";
        Assert.IsTrue(change.CanChange);
    }

    [TestMethod]
    public async Task A_change_sends_the_number_and_reports_the_new_address()
    {
        var change = Change();
        change.Input = "30";

        Assert.IsTrue(await change.ChangeAsync());

        CollectionAssert.AreEqual(new[] { 30u }, _gateway.AddressesRequested);
        Assert.AreEqual("10.66.0.30", change.Moved);
        Assert.IsFalse(change.IsChanging);
    }

    [TestMethod]
    public async Task A_taken_address_names_the_peer_on_the_field()
    {
        _gateway.AddressReply = host => Task.FromResult(
            new RequestAddressResponse { Error = Device.Taken(host, "desk-01") });
        var change = Change();
        change.Input = "22";

        Assert.IsFalse(await change.ChangeAsync());

        Assert.AreEqual("10.66.0.22 is used by desk-01. Pick a free address.", change.FieldError);
        Assert.IsFalse(change.HasError);
        Assert.IsFalse(change.CanChange);
        change.Input = "30";
        Assert.IsNull(change.FieldError);
        Assert.IsTrue(change.CanChange);
    }

    [TestMethod]
    public async Task Other_refusals_show_above_the_field()
    {
        _gateway.AddressReply = _ => Task.FromResult(new RequestAddressResponse
        {
            Error = Bundles.AgentError(new AgentError { Busy = new AgentError.Types.Busy() }),
        });
        var change = Change();
        change.Input = "30";

        Assert.IsFalse(await change.ChangeAsync());

        Assert.AreEqual("GrouPN is busy with another change. Try again in a moment.", change.Error);
        Assert.IsNull(change.FieldError);
        Assert.IsTrue(change.CanChange);
    }

    [TestMethod]
    public async Task A_lost_answer_says_the_change_may_have_happened()
    {
        _gateway.AddressReply = _ =>
            Task.FromException<RequestAddressResponse>(new AgentUnavailableException("late", null));
        var change = Change();
        change.Input = "30";

        Assert.IsFalse(await change.ChangeAsync());

        Assert.AreEqual(
            "GrouPN can't tell whether the address changed. Check My address on Status.",
            change.Error);
    }

    [TestMethod]
    public async Task Nothing_is_sent_twice_while_a_change_is_in_flight()
    {
        var answer = new TaskCompletionSource<RequestAddressResponse>();
        _gateway.AddressReply = _ => answer.Task;
        var change = Change();
        change.Input = "30";

        var first = change.ChangeAsync();
        Assert.IsTrue(change.IsChanging);
        Assert.IsFalse(change.CanChange);
        Assert.IsFalse(change.CanEdit);
        Assert.IsFalse(await change.ChangeAsync());

        answer.SetResult(new RequestAddressResponse { Lease = Device.Lease(30) });
        Assert.IsTrue(await first);
        CollectionAssert.AreEqual(new[] { 30u }, _gateway.AddressesRequested);
    }
}
