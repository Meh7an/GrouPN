using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class StatusViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeClipboard _clipboard = new();
    private readonly ManualDelay _delay = new();

    private StatusViewModel Model(AgentStatus status)
    {
        var model = new StatusViewModel(
            _gateway,
            _clipboard,
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        model.Apply(status);
        return model;
    }

    private static List<string> Labels(StatusViewModel model) =>
        model.Routes.Select(line => line.Label).ToList();

    [TestMethod]
    public void Off_without_rules_offers_connect_and_shows_everything_direct()
    {
        var model = Model(Statuses.Off());

        Assert.AreEqual(HeroState.Off, model.HeroState);
        Assert.AreEqual(HeroAction.Connect, model.HeroAction);
        Assert.AreEqual("Connect", model.ActionLabel);
        Assert.AreEqual("Off", model.Title);
        Assert.AreEqual("Nothing goes through the VPN", model.Subtitle);
        CollectionAssert.AreEqual(new[] { "Everything · direct" }, Labels(model));
        Assert.AreEqual(TrayMark.Off, model.TrayMark);
        Assert.AreEqual("GrouPN · Off", model.TrayLine);
        Assert.AreEqual("GrouPN: off.", model.Tooltip);
        Assert.AreEqual("Quit GrouPN", model.QuitLabel);
        Assert.IsTrue(model.IsConnectWithVisible);
        Assert.AreEqual("Reachable by peers once you connect", model.AddressNote);
        Assert.AreEqual("No rules", model.RulesSummary);
    }

    [TestMethod]
    public void Off_with_always_rules_shows_them_through_reality()
    {
        var model = Model(Statuses.Off(always: 3, never: 2));

        Assert.AreEqual(HeroState.OffRules, model.HeroState);
        Assert.AreEqual("Off · 3 rules active", model.Title);
        Assert.AreEqual("Always rules still use the VPN", model.Subtitle);
        CollectionAssert.AreEqual(
            new[] { "3 always rules · through REALITY", "Everything else · direct" },
            Labels(model));
        Assert.AreEqual(RoutePattern.Through, model.Routes[0].Pattern);
        Assert.AreEqual(RoutePattern.Direct, model.Routes[1].Pattern);
        Assert.AreEqual(TrayMark.OffRules, model.TrayMark);
        Assert.AreEqual("GrouPN: off. 3 always rules still use the VPN.", model.Tooltip);
        Assert.AreEqual("3 always via VPN, 2 never via VPN", model.RulesSummary);
    }

    [TestMethod]
    public void Off_with_one_always_rule_uses_the_singular()
    {
        var model = Model(Statuses.Off(always: 1));

        Assert.AreEqual("Off · 1 rule active", model.Title);
        Assert.AreEqual("1 always rule · through REALITY", model.Routes[0].Label);
        Assert.AreEqual("GrouPN: off. 1 always rule still uses the VPN.", model.Tooltip);
    }

    [TestMethod]
    public void Connected_matches_the_design()
    {
        var model = Model(Statuses.Connected());

        Assert.AreEqual(HeroState.Connected, model.HeroState);
        Assert.AreEqual("Disconnect", model.ActionLabel);
        Assert.AreEqual("Connected", model.Title);
        Assert.AreEqual("Full profile · since 09:14", model.Subtitle);
        CollectionAssert.AreEqual(
            new[]
            {
                "LAN · through the VPN",
                "Internet · through REALITY",
                "2 never rules · direct",
            },
            Labels(model));
        Assert.AreEqual(
            "Routes now: LAN · through the VPN; Internet · through REALITY; "
                + "2 never rules · direct",
            model.RoutesName);
        Assert.AreEqual(
            "GrouPN: connected in Full since 09:14. 3 always rules, 2 never rules.",
            model.Tooltip);
        Assert.AreEqual("GrouPN · Connected in Full", model.TrayLine);
        Assert.AreEqual("Quit GrouPN (VPN stays on)", model.QuitLabel);
        Assert.AreEqual(2, model.ProfileIndex);
        Assert.AreEqual("REALITY", model.ExitName);
        Assert.IsTrue(model.IsAddressRowVisible);
        Assert.IsTrue(model.IsExitRowVisible);
        Assert.IsTrue(model.IsRulesRowVisible);
        Assert.IsFalse(model.IsDownBannerVisible);
        Assert.IsNull(model.AddressNote);
    }

    [TestMethod]
    public void Connected_since_yesterday_shows_the_day()
    {
        var yesterday = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(
            FixedTime.Now.AddDays(-1));
        var model = Model(Statuses.Connected(since: yesterday));

        Assert.AreEqual("Full profile · since November 27", model.Subtitle);
    }

    [TestMethod]
    public void Connecting_offers_cancel_and_holds_the_profile()
    {
        var model = Model(Statuses.Connecting());

        Assert.AreEqual(HeroAction.Cancel, model.HeroAction);
        Assert.AreEqual("Cancel", model.ActionLabel);
        Assert.AreEqual("Connecting…", model.Title);
        Assert.AreEqual("Full profile", model.Subtitle);
        CollectionAssert.AreEqual(new[] { "Starting the tunnel to the server" }, Labels(model));
        Assert.AreEqual(RoutePattern.Waiting, model.Routes[0].Pattern);
        Assert.IsTrue(model.IsProfileHintVisible);
        Assert.IsTrue(model.IsExitRowVisible);
        Assert.IsFalse(model.IsRulesRowVisible);
        Assert.AreEqual(TrayMark.Connecting, model.TrayMark);
        Assert.AreEqual("GrouPN: connecting in Full.", model.Tooltip);
    }

    [TestMethod]
    public void Down_with_always_rules_shows_them_bypassed()
    {
        var model = Model(Statuses.Down());

        Assert.AreEqual(HeroState.Down, model.HeroState);
        Assert.AreEqual(HeroAction.Disconnect, model.HeroAction);
        Assert.AreEqual("VPN down, rules bypassed", model.Title);
        Assert.AreEqual("Full profile · down since 09:14", model.Subtitle);
        CollectionAssert.AreEqual(
            new[]
            {
                "LAN · unreachable until the tunnel returns",
                "3 always rules · direct for now",
                "Internet · waiting for the tunnel",
            },
            Labels(model));
        Assert.AreEqual(RoutePattern.Bypassed, model.Routes[1].Pattern);
        Assert.IsTrue(model.IsDownBannerVisible);
        Assert.IsFalse(model.IsAddressRowVisible);
        Assert.AreEqual(TrayMark.Down, model.TrayMark);
        Assert.AreEqual(
            "GrouPN: VPN down, reconnecting. 3 always rules go direct until it is back.",
            model.Tooltip);
        Assert.AreEqual("GrouPN · VPN down, reconnecting", model.TrayLine);
    }

    [TestMethod]
    public void Down_without_rules_says_vpn_down()
    {
        var model = Model(Statuses.Down(always: 0, never: 0));

        Assert.AreEqual("VPN down", model.Title);
        Assert.AreEqual("GrouPN: VPN down, reconnecting.", model.Tooltip);
    }

    [TestMethod]
    public void Tooltip_never_passes_the_windows_limit()
    {
        uint many = 4_000_000_000;
        var statuses = new[]
        {
            Statuses.Off(many, many),
            Statuses.Connecting(),
            Statuses.Connected(many, many),
            Statuses.Down(many, many),
            Statuses.FirstRun(),
        };
        foreach (var status in statuses)
        {
            var model = Model(status);
            Assert.IsLessThanOrEqualTo(StatusViewModel.MaxTooltipLength, model.Tooltip.Length);
            model.SetUnreachable();
            Assert.IsLessThanOrEqualTo(StatusViewModel.MaxTooltipLength, model.Tooltip.Length);
        }
    }

    [TestMethod]
    public void Unreachable_and_first_run_have_their_own_tray_lines()
    {
        var model = Model(Statuses.FirstRun());
        Assert.IsFalse(model.HasProfile);
        Assert.AreEqual("GrouPN · Not set up yet", model.TrayLine);
        Assert.AreEqual("GrouPN: not set up yet.", model.Tooltip);
        Assert.AreEqual("Copy my address", model.CopyAddressMenuLabel);
        Assert.IsFalse(model.CopyAddressCommand.CanExecute(null));

        model.SetUnreachable();
        Assert.AreEqual("GrouPN · Can't reach the service", model.TrayLine);
        Assert.AreEqual("GrouPN: can't reach the GrouPN service.", model.Tooltip);
        Assert.AreEqual(TrayMark.Off, model.TrayMark);
    }

    [TestMethod]
    public async Task Hero_connects_while_off_and_disconnects_while_up()
    {
        var model = Model(Statuses.Off());
        await model.HeroCommand.ExecuteAsync(null);
        Assert.AreEqual(1, _gateway.Connects);

        model.Apply(Statuses.Connected());
        await model.HeroCommand.ExecuteAsync(null);
        Assert.AreEqual(1, _gateway.Disconnects);

        model.Apply(Statuses.Connecting());
        await model.HeroCommand.ExecuteAsync(null);
        Assert.AreEqual(2, _gateway.Disconnects);
        Assert.IsNull(model.ActionError);
    }

    [TestMethod]
    public async Task Hero_shows_why_the_agent_refused()
    {
        _gateway.ConnectReply = () => new ConnectResponse
        {
            Error = Bundles.AgentError(new AgentError { Busy = new AgentError.Types.Busy() }),
        };
        var model = Model(Statuses.Off());

        await model.HeroCommand.ExecuteAsync(null);

        Assert.AreEqual(
            "GrouPN is busy with another change. Try again in a moment.",
            model.ActionError);
        Assert.IsTrue(model.HasActionError);

        // The next call that succeeds takes the banner away.
        _gateway.ConnectReply = () => new ConnectResponse { Done = new Done() };
        await model.HeroCommand.ExecuteAsync(null);
        Assert.IsNull(model.ActionError);
        Assert.IsFalse(model.HasActionError);
    }

    [TestMethod]
    public void Address_note_and_popup_line_follow_the_state()
    {
        var model = Model(Statuses.Off());
        Assert.IsTrue(model.HasAddressNote);
        Assert.AreEqual("Exit route REALITY · 10.66.0.21", model.PopupExitLine);

        model.Apply(Statuses.Connected());
        Assert.IsFalse(model.HasAddressNote);

        model.Apply(Statuses.FirstRun());
        Assert.AreEqual("Exit route REALITY", model.PopupExitLine);
    }

    [TestMethod]
    public async Task Hero_reports_an_agent_that_went_away()
    {
        _gateway.ConnectReply = () =>
            throw new Agent.AgentUnavailableException("gone", null);
        var model = Model(Statuses.Off());

        await model.HeroCommand.ExecuteAsync(null);

        Assert.AreEqual("Can't reach the GrouPN service.", model.ActionError);
    }

    [TestMethod]
    public async Task Copy_address_fills_the_clipboard_and_shows_the_notice()
    {
        var model = Model(Statuses.Connected());
        Assert.AreEqual("Copy my address (10.66.0.21)", model.CopyAddressMenuLabel);

        var copy = model.CopyAddressCommand.ExecuteAsync(null);
        Assert.AreEqual("10.66.0.21", _clipboard.Text);
        Assert.IsTrue(model.IsAddressCopied);
        Assert.AreEqual("Address copied", model.CopyButtonLabel);

        _delay.ReleaseAll();
        await copy;
        Assert.IsFalse(model.IsAddressCopied);
        Assert.AreEqual("Copy address", model.CopyButtonLabel);
    }

    [TestMethod]
    public void Reconnecting_to_the_service_keeps_the_last_status_with_controls_off()
    {
        var model = Model(Statuses.Connected());

        model.SetServiceReconnecting();

        Assert.IsTrue(model.IsServiceReconnecting);
        Assert.AreEqual(HeroState.Connected, model.HeroState);
        Assert.AreEqual("Connected", model.Title);
        Assert.IsFalse(model.HeroCommand.CanExecute(null));
        Assert.IsFalse(model.CanSwitch);
        Assert.IsFalse(model.CanChangeAddress);
        Assert.AreEqual(TrayMark.Connected, model.TrayMark);
        Assert.AreEqual("GrouPN · Connected in Full", model.TrayLine);
        Assert.AreEqual(
            "GrouPN: connected in Full since 09:14. 3 always rules, 2 never rules.",
            model.Tooltip);
        Assert.AreEqual("Quit GrouPN (VPN stays on)", model.QuitLabel);

        model.Apply(Statuses.Connected());
        Assert.IsFalse(model.IsServiceReconnecting);
        Assert.IsTrue(model.HeroCommand.CanExecute(null));
        Assert.IsTrue(model.CanSwitch);

        model.SetServiceReconnecting();
        model.SetUnreachable();
        Assert.IsFalse(model.IsServiceReconnecting);
        Assert.AreEqual(TrayMark.Off, model.TrayMark);
        Assert.AreEqual("GrouPN · Can't reach the service", model.TrayLine);
    }

    [TestMethod]
    public void A_crash_loop_shows_the_banner_and_the_tooltip_sentence()
    {
        var model = Model(Statuses.CrashLoop());

        Assert.IsTrue(model.IsCrashLoopBannerVisible);
        Assert.AreEqual(HeroState.Connected, model.HeroState);
        // Both sentences and the rules don't fit in 127 characters, so the rules go.
        Assert.AreEqual(
            "GrouPN: connected in Full since 09:14. "
                + "Part of GrouPN keeps stopping. It tries again every minute.",
            model.Tooltip);

        var fewRules = Statuses.Connected(always: 0, never: 1);
        model.Apply(Statuses.With(fewRules, Statuses.CrashLoop().Health));
        Assert.AreEqual(
            "GrouPN: connected in Full since 09:14. "
                + "Part of GrouPN keeps stopping. It tries again every minute. 1 never rule.",
            model.Tooltip);

        model.Apply(Statuses.With(Statuses.Connected(), Statuses.Health()));
        Assert.IsFalse(model.IsCrashLoopBannerVisible);
        Assert.AreEqual(
            "GrouPN: connected in Full since 09:14. 3 always rules, 2 never rules.",
            model.Tooltip);
    }

    [TestMethod]
    public void A_crash_loop_banner_hides_while_the_service_is_away()
    {
        var model = Model(Statuses.CrashLoop());

        model.SetServiceReconnecting();
        Assert.IsTrue(model.IsCrashLoopBannerVisible);

        model.SetUnreachable();
        Assert.IsFalse(model.IsCrashLoopBannerVisible);
        Assert.AreEqual("GrouPN: can't reach the GrouPN service.", model.Tooltip);
    }

    [TestMethod]
    public void A_reconnect_for_the_stream_says_since_when_the_server_has_not_replied()
    {
        var model = Model(Statuses.StaleStream(sendOnlyFor: 40, ReconnectCause.Stream));

        Assert.AreEqual(HeroState.Reconnecting, model.HeroState);
        Assert.AreEqual("Reconnecting…", model.Title);
        // FixedTime is 09:30:00; the stream went send-only 40 s earlier.
        Assert.AreEqual("No reply from the server since 09:29", model.Subtitle);
        Assert.IsFalse(model.IsCrashLoopBannerVisible);
        Assert.IsFalse(model.IsDownBannerVisible);
    }

    [TestMethod]
    public void A_stream_reconnect_without_send_only_uses_the_reconnect_time()
    {
        var model = Model(Statuses.With(
            Statuses.StaleStream(sendOnlyFor: 0, ReconnectCause.Stream),
            Statuses.Health()));

        Assert.AreEqual("No reply from the server since 09:14", model.Subtitle);
    }

    [TestMethod]
    public void A_send_only_stream_counts_as_stale_after_fifteen_seconds()
    {
        var fresh = Model(Statuses.StaleStream(sendOnlyFor: 10, ReconnectCause.Network));
        Assert.AreEqual("Full profile · dropped at 09:14", fresh.Subtitle);

        var stale = Model(Statuses.StaleStream(sendOnlyFor: 16, ReconnectCause.Network));
        Assert.AreEqual("No reply from the server since 09:29", stale.Subtitle);

        // An agent before revision 8 names no cause.
        var older = Model(Statuses.StaleStream(sendOnlyFor: 16, cause: null));
        Assert.AreEqual("No reply from the server since 09:29", older.Subtitle);
    }

    [TestMethod]
    public void A_send_only_stream_while_connected_keeps_the_hero_connected()
    {
        var status = Statuses.With(
            Statuses.Connected(),
            Statuses.StaleStream(sendOnlyFor: 40, ReconnectCause.Stream).Health);

        var model = Model(status);

        Assert.AreEqual(HeroState.Connected, model.HeroState);
        Assert.AreEqual("Full profile · since 09:14", model.Subtitle);
    }
}
