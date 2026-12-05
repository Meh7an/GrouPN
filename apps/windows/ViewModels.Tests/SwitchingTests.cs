using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class SwitchingTests
{
    private readonly FakeGateway _gateway = new();
    private readonly ManualDelay _delay = new();

    private StatusViewModel Model(AgentStatus status)
    {
        var model = new StatusViewModel(
            _gateway,
            new FakeClipboard(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        model.Apply(status);
        return model;
    }

    private static List<string> Changes(StatusViewModel model)
    {
        var names = new List<string>();
        model.PropertyChanged += (_, args) => names.Add(args.PropertyName ?? "");
        return names;
    }

    private static Error Refusal(AgentError error) => Bundles.AgentError(error);

    [TestMethod]
    public void Pickers_take_a_change_only_while_off_up_or_down()
    {
        Assert.IsTrue(Model(Statuses.Off()).CanSwitch);
        Assert.IsTrue(Model(Statuses.Connected()).CanSwitch);
        Assert.IsTrue(Model(Statuses.Down()).CanSwitch);
        Assert.IsFalse(Model(Statuses.Connecting()).CanSwitch);
        Assert.IsFalse(Model(Statuses.Reconnecting()).CanSwitch);
        Assert.IsFalse(Model(Statuses.FirstRun()).CanSwitch);

        var model = Model(Statuses.Connected());
        model.SetUnreachable();
        Assert.IsFalse(model.CanSwitch);
    }

    [TestMethod]
    public async Task Picking_a_profile_while_connected_shows_what_the_agent_reports()
    {
        var model = Model(Statuses.Connected());

        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);

        CollectionAssert.AreEqual(new[] { Profile.Lan }, _gateway.ProfilesSet);
        // Nothing moves ahead of the agent: the status stream brings the new profile.
        Assert.AreEqual(2, model.ProfileIndex);
        model.Apply(Statuses.Selecting(Statuses.Connected(), Profile.Lan, Exit.Reality));
        Assert.AreEqual(0, model.ProfileIndex);
        Assert.AreEqual("LAN profile · since 09:14", model.Subtitle);
        Assert.AreEqual("GrouPN · Connected in LAN", model.TrayLine);
        Assert.IsNull(model.ActionError);
        Assert.IsTrue(model.CanSwitch);
    }

    [TestMethod]
    public async Task Picking_a_profile_while_off_does_not_connect()
    {
        var model = Model(Statuses.Off());

        await model.SelectProfileCommand.ExecuteAsync(Profile.Internet);

        CollectionAssert.AreEqual(new[] { Profile.Internet }, _gateway.ProfilesSet);
        Assert.AreEqual(0, _gateway.Connects);
        model.Apply(Statuses.Selecting(Statuses.Off(), Profile.Internet, Exit.Reality));
        Assert.AreEqual(1, model.ProfileIndex);
        Assert.AreEqual(HeroAction.Connect, model.HeroAction);
    }

    [TestMethod]
    public async Task Picking_from_down_restarts_with_the_new_profile()
    {
        var model = Model(Statuses.Down());

        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);
        model.Apply(Statuses.Selecting(Statuses.Connecting(), Profile.Lan, Exit.Reality));

        CollectionAssert.AreEqual(new[] { Profile.Lan }, _gateway.ProfilesSet);
        Assert.AreEqual(HeroState.Connecting, model.HeroState);
        Assert.AreEqual("LAN profile", model.Subtitle);
        Assert.AreEqual(0, model.ProfileIndex);
        Assert.IsFalse(model.CanSwitch);
        Assert.IsTrue(model.IsProfileHintVisible);
    }

    [TestMethod]
    public async Task A_picker_moved_by_its_binding_sends_nothing()
    {
        var model = Model(Statuses.Connected());

        model.PickProfileAt(2);
        model.PickProfileAt(-1);
        model.PickProfileAt(3);
        Assert.IsEmpty(_gateway.ProfilesSet);

        model.PickProfileAt(1);
        await Wait.Until(() => model.CanSwitch);
        CollectionAssert.AreEqual(new[] { Profile.Internet }, _gateway.ProfilesSet);
    }

    [TestMethod]
    public async Task Picking_the_current_choice_sends_nothing_and_shows_it_again()
    {
        var model = Model(Statuses.Connected());
        var changes = Changes(model);

        await model.SelectProfileCommand.ExecuteAsync(Profile.Full);
        await model.SelectExitCommand.ExecuteAsync(Exit.Reality);

        Assert.IsEmpty(_gateway.ProfilesSet);
        Assert.IsEmpty(_gateway.ExitsSet);
        CollectionAssert.Contains(changes, nameof(StatusViewModel.ProfileIndex));
        CollectionAssert.Contains(changes, nameof(StatusViewModel.Exit));
    }

    [TestMethod]
    public async Task Picking_while_the_tunnel_starts_sends_nothing()
    {
        var model = Model(Statuses.Connecting());

        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);
        await model.SelectExitCommand.ExecuteAsync(Exit.Cdn);

        Assert.IsEmpty(_gateway.ProfilesSet);
        Assert.IsEmpty(_gateway.ExitsSet);
    }

    [TestMethod]
    public async Task A_switch_in_flight_holds_every_picker()
    {
        var answer = new TaskCompletionSource<SetProfileResponse>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        _gateway.SetProfileReply = () => answer.Task;
        var model = Model(Statuses.Connected());

        var first = model.SelectProfileCommand.ExecuteAsync(Profile.Lan);
        Assert.IsFalse(model.CanSwitch);
        // A second pick, from the tray say, is dropped while the first is in flight.
        await model.SelectProfileCommand.ExecuteAsync(Profile.Internet);
        await model.SelectExitCommand.ExecuteAsync(Exit.Cdn);
        CollectionAssert.AreEqual(new[] { Profile.Lan }, _gateway.ProfilesSet);
        Assert.IsEmpty(_gateway.ExitsSet);

        answer.SetResult(new SetProfileResponse { Done = new Done() });
        await first;
        Assert.IsTrue(model.CanSwitch);
    }

    [TestMethod]
    public async Task A_refused_switch_says_why_and_the_picker_goes_back()
    {
        _gateway.SetProfileReply = () => Task.FromResult(new SetProfileResponse
        {
            Error = Refusal(new AgentError { Busy = new AgentError.Types.Busy() }),
        });
        var model = Model(Statuses.Connected());
        var changes = Changes(model);

        await model.SelectProfileCommand.ExecuteAsync(Profile.Internet);

        Assert.AreEqual(
            "GrouPN is busy with another change. Try again in a moment.",
            model.ActionError);
        Assert.AreEqual(2, model.ProfileIndex);
        Assert.AreEqual(HeroState.Connected, model.HeroState);
        Assert.IsTrue(model.CanSwitch);
        // The picker hears the agent's profile again after the refusal, so a moved one goes back.
        Assert.IsGreaterThan(
            changes.LastIndexOf(nameof(StatusViewModel.ActionError)),
            changes.LastIndexOf(nameof(StatusViewModel.ProfileIndex)));
    }

    [TestMethod]
    public async Task An_exit_route_the_device_lacks_is_refused_in_words()
    {
        _gateway.SetExitReply = () => Task.FromResult(new SetExitResponse
        {
            Error = Refusal(new AgentError
            {
                ExitUnavailable = new AgentError.Types.ExitUnavailable { Exit = Exit.Cdn },
            }),
        });
        var model = Model(Statuses.WithCdn(Statuses.Connected()));

        await model.SelectExitCommand.ExecuteAsync(Exit.Cdn);

        Assert.AreEqual("This device can't use the CDN fallback exit route.", model.ActionError);
        Assert.AreEqual(Exit.Reality, model.Exit);
    }

    [TestMethod]
    public async Task A_switch_to_an_agent_that_went_away_says_so()
    {
        _gateway.SetProfileReply = () =>
            throw new AgentUnavailableException("gone", null);
        var model = Model(Statuses.Connected());

        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);

        Assert.AreEqual("Can't reach the GrouPN service.", model.ActionError);
        Assert.IsTrue(model.CanSwitch);
    }

    [TestMethod]
    public async Task A_switch_that_succeeds_clears_an_earlier_refusal()
    {
        _gateway.SetProfileReply = () => Task.FromResult(new SetProfileResponse
        {
            Error = Refusal(new AgentError { Busy = new AgentError.Types.Busy() }),
        });
        var model = Model(Statuses.Connected());
        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);
        Assert.IsTrue(model.HasActionError);

        _gateway.SetProfileReply = () =>
            Task.FromResult(new SetProfileResponse { Done = new Done() });
        await model.SelectProfileCommand.ExecuteAsync(Profile.Lan);

        Assert.IsFalse(model.HasActionError);
    }

    [TestMethod]
    public async Task Changing_the_exit_shows_the_reconnect_then_the_new_route()
    {
        var model = Model(Statuses.WithCdn(Statuses.Connected()));

        await model.SelectExitCommand.ExecuteAsync(Exit.Cdn);
        CollectionAssert.AreEqual(new[] { Exit.Cdn }, _gateway.ExitsSet);

        model.Apply(Statuses.WithCdn(
            Statuses.Selecting(Statuses.Reconnecting(), Profile.Full, Exit.Cdn)));
        Assert.AreEqual(HeroState.Reconnecting, model.HeroState);
        Assert.AreEqual("CDN fallback", model.ExitName);
        Assert.IsTrue(model.IsExitRowVisible);
        Assert.IsFalse(model.CanSwitch);

        model.Apply(Statuses.WithCdn(
            Statuses.Selecting(Statuses.Connected(), Profile.Full, Exit.Cdn)));
        Assert.AreEqual(HeroState.Connected, model.HeroState);
        Assert.IsTrue(model.CanSwitch);
        Assert.AreEqual("Internet · through the CDN fallback", model.Routes[1].Label);
        Assert.AreEqual("Exit route CDN fallback · 10.66.0.21", model.PopupExitLine);
    }

    [TestMethod]
    public void The_tray_names_a_route_that_is_not_set_up()
    {
        var model = Model(Statuses.Connected());
        Assert.AreEqual("REALITY", model.ExitMenuLabel(Exit.Reality));
        Assert.AreEqual("CDN fallback (not set up yet)", model.ExitMenuLabel(Exit.Cdn));

        model.Apply(Statuses.WithCdn(Statuses.Connected()));
        Assert.AreEqual("CDN fallback", model.ExitMenuLabel(Exit.Cdn));
    }

    [TestMethod]
    public void The_tray_items_are_on_only_when_the_switch_can_go()
    {
        var model = Model(Statuses.Connected());
        Assert.IsTrue(model.SelectProfileCommand.CanExecute(Profile.Lan));
        Assert.IsTrue(model.SelectExitCommand.CanExecute(Exit.Reality));
        Assert.IsFalse(model.SelectExitCommand.CanExecute(Exit.Cdn));

        model.Apply(Statuses.WithCdn(Statuses.Connected()));
        Assert.IsTrue(model.SelectExitCommand.CanExecute(Exit.Cdn));

        model.Apply(Statuses.WithCdn(Statuses.Reconnecting()));
        Assert.IsFalse(model.SelectProfileCommand.CanExecute(Profile.Lan));
        Assert.IsFalse(model.SelectExitCommand.CanExecute(Exit.Cdn));
    }

    [TestMethod]
    public void The_exit_dialog_offers_only_a_route_the_device_can_use()
    {
        var picker = Model(Statuses.Connected()).CreateExitPicker();

        Assert.AreEqual(Exit.Reality, picker.Chosen);
        Assert.IsTrue(picker.IsRealityOffered);
        Assert.IsFalse(picker.IsCdnOffered);
        Assert.IsTrue(picker.IsCdnNoteVisible);
        Assert.AreEqual("Use REALITY", picker.UseLabel);
        Assert.IsFalse(picker.CanUse);

        picker.Chosen = Exit.Cdn;
        Assert.AreEqual("Use CDN fallback", picker.UseLabel);
        Assert.IsFalse(picker.CanUse);
    }

    [TestMethod]
    public void The_exit_dialog_switches_only_to_another_route()
    {
        var picker = Model(Statuses.WithCdn(Statuses.Connected())).CreateExitPicker();
        Assert.IsFalse(picker.IsCdnNoteVisible);

        picker.Chosen = Exit.Cdn;
        Assert.IsTrue(picker.CanUse);

        picker.Chosen = Exit.Reality;
        Assert.IsFalse(picker.CanUse);
    }
}
