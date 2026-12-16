using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Network;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AdapterTests
{
    private readonly FakeGateway _gateway = new();

    private static AdapterRule Prefer(uint priority) =>
        new() { Kind = AdapterRuleKind.Prefer, Priority = priority };

    private static AdapterStatus Adapter(
        string id,
        string name,
        AdapterKind kind,
        AdapterRule? rule = null,
        AdapterSkip? skipped = null,
        bool tunnel = false,
        bool direct = false,
        bool present = true)
    {
        var adapter = new AdapterStatus
        {
            Id = id,
            Name = present ? name : "",
            Present = present,
            Usable = present && skipped is not (AdapterSkip.LinkDown or AdapterSkip.NoAddress),
            Rule = rule ?? new AdapterRule { Kind = AdapterRuleKind.Automatic },
            CarriesTunnel = tunnel,
            CarriesDirect = direct,
        };
        if (present)
        {
            adapter.Kind = kind;
        }
        if (skipped is { } skip)
        {
            adapter.Skipped = skip;
        }
        return adapter;
    }

    /// <summary>The design's page: Ethernet then Wi-Fi preferred, Tailscale, a VM switch, a dock.</summary>
    private static List<AdapterStatus> Sample(bool failover = false) =>
    [
        Adapter(
            "eth",
            "Ethernet",
            AdapterKind.Wired,
            Prefer(10),
            skipped: failover ? AdapterSkip.Failing : null,
            tunnel: !failover,
            direct: true),
        Adapter("wifi", "Wi-Fi", AdapterKind.Wireless, Prefer(20), tunnel: failover),
        Adapter("ts", "Tailscale", AdapterKind.Tunnel, skipped: AdapterSkip.Tailscale),
        Adapter(
            "vm",
            "vEthernet (Default Switch)",
            AdapterKind.Virtual,
            skipped: AdapterSkip.Virtual),
        Adapter(
            "{5E1A-DOCK}",
            "USB dock Ethernet",
            AdapterKind.Wired,
            new AdapterRule { Kind = AdapterRuleKind.Never },
            present: false),
    ];

    private static AgentStatus WithAdapters(
        AgentStatus status,
        IEnumerable<AdapterStatus> adapters,
        AdapterEnforcement enforcement = AdapterEnforcement.Exact)
    {
        status.Adapters.Add(adapters);
        status.AdapterEnforcement = enforcement;
        return status;
    }

    private AdaptersViewModel Page(IEnumerable<AdapterStatus> adapters)
    {
        var page = new AdaptersViewModel(_gateway);
        page.Apply(WithAdapters(Statuses.Connected(), adapters));
        return page;
    }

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

    [TestMethod]
    public void The_page_lists_adapters_in_try_order_with_rule_and_state()
    {
        var page = Page(Sample());

        CollectionAssert.AreEqual(
            new[]
            {
                "Ethernet",
                "Wi-Fi",
                "Tailscale",
                "vEthernet (Default Switch)",
                "Adapter not on this device",
            },
            page.Rows.Select(row => row.Name).ToList());
        CollectionAssert.AreEqual(
            new[] { "Preferred, 1st", "Preferred, 2nd", "Automatic", "Automatic", "Never" },
            page.Rows.Select(row => row.RuleLine).ToList());
        CollectionAssert.AreEqual(
            new[]
            {
                "In use: tunnel and direct traffic",
                "Ready",
                "Skipped: Tailscale. Choose Preferred to use it.",
                "Skipped: virtual adapter. Choose Preferred to use it.",
                "Not connected now",
            },
            page.Rows.Select(row => row.StateLine).ToList());
        Assert.IsTrue(page.Rows[0].IsInUse);
        Assert.IsFalse(page.Rows[0].CanMoveUp);
        Assert.IsTrue(page.Rows[0].CanMoveDown);
        Assert.IsTrue(page.Rows[1].CanMoveUp);
        Assert.IsFalse(page.Rows[1].CanMoveDown);
        Assert.IsFalse(page.Rows[2].CanMoveUp || page.Rows[2].CanMoveDown);
        Assert.AreEqual("Rule for Wi-Fi", page.Rows[1].MenuName);
        Assert.AreEqual("Wi-Fi, Preferred, 2nd, Ready", page.Rows[1].AccessibleName);
        Assert.IsFalse(page.Rows[1].HasIdLine);
        Assert.AreEqual("{5E1A-DOCK}", page.Rows[4].IdLine);
        Assert.AreEqual(
            "Adapter not on this device, Never, Not connected now",
            page.Rows[4].AccessibleName);
        Assert.AreEqual(
            "GrouPN keeps its traffic on the adapter these rules choose.",
            page.EnforcementNote);
        Assert.IsFalse(page.IsNotApplied);
        Assert.IsFalse(page.IsEmpty);
    }

    [TestMethod]
    public void A_device_that_does_not_apply_adapter_rules_says_so()
    {
        var page = new AdaptersViewModel(_gateway);
        page.Apply(WithAdapters(Statuses.Off(), [], AdapterEnforcement.NotYet));

        Assert.IsTrue(page.IsEmpty);
        Assert.IsTrue(page.IsNotApplied);
        StringAssert.StartsWith(page.EnforcementNote, "Rules are saved, but this device does not");
        StringAssert.StartsWith(page.EmptyBody, "This device does not list its network adapters");

        page.Apply(WithAdapters(Statuses.Off(), Sample(), AdapterEnforcement.BestEffort));
        StringAssert.Contains(page.EnforcementNote, "may still send some traffic another way");
        Assert.IsFalse(page.IsNotApplied);
    }

    [TestMethod]
    public void A_device_that_applies_rules_but_lists_no_adapter_says_none_was_found()
    {
        var page = new AdaptersViewModel(_gateway);
        page.Apply(WithAdapters(Statuses.Off(), [], AdapterEnforcement.Exact));

        Assert.IsTrue(page.IsEmpty);
        StringAssert.StartsWith(page.EmptyBody, "GrouPN found no network adapters on this device.");
    }

    [TestMethod]
    public async Task A_rule_change_says_the_rule_now_and_picking_the_same_one_changes_nothing()
    {
        var page = Page(Sample());
        var said = new List<(string Id, string Text)>();
        page.Changed += (_, args) => said.Add(args);

        Assert.IsTrue(await page.SetRuleAsync(page.Rows[2], AdaptersViewModel.PreferredIndex));
        Assert.IsTrue(await page.SetRuleAsync(page.Rows[1], AdaptersViewModel.NeverIndex));
        Assert.IsTrue(await page.SetRuleAsync(page.Rows[4], AdaptersViewModel.AutomaticIndex));
        Assert.IsFalse(await page.SetRuleAsync(page.Rows[0], AdaptersViewModel.PreferredIndex));

        CollectionAssert.AreEqual(
            new[]
            {
                ("ts", "Tailscale: Preferred, 3rd"),
                ("wifi", "Wi-Fi: Never"),
                ("{5E1A-DOCK}", "Adapter not on this device: Automatic"),
            },
            said);
    }

    [TestMethod]
    public async Task A_refused_rule_change_says_nothing_and_reports_false()
    {
        _gateway.AdapterRefusal = Bundles.AgentError(new AgentError { Busy = new() });
        var page = Page(Sample());
        var said = false;
        page.Changed += (_, _) => said = true;

        Assert.IsFalse(await page.SetRuleAsync(page.Rows[2], AdaptersViewModel.NeverIndex));

        Assert.IsFalse(said);
        Assert.IsTrue(page.HasError);
    }

    [TestMethod]
    public async Task A_rule_menu_sets_never_clears_to_automatic_and_prefers_last()
    {
        var page = Page(Sample());

        await page.SetRuleAsync(page.Rows[2], AdaptersViewModel.PreferredIndex);
        await page.SetRuleAsync(page.Rows[1], AdaptersViewModel.NeverIndex);
        await page.SetRuleAsync(page.Rows[4], AdaptersViewModel.AutomaticIndex);
        await page.SetRuleAsync(page.Rows[0], AdaptersViewModel.PreferredIndex);

        CollectionAssert.AreEqual(
            new[] { "prefer 30 ts", "never wifi", "auto {5E1A-DOCK}" },
            _gateway.AdapterChanges);
        Assert.IsNull(page.Error);
    }

    [TestMethod]
    public async Task Moving_swaps_two_preferred_adapters_and_announces_the_new_place()
    {
        var page = Page(Sample());
        (string Id, string Text)? moved = null;
        page.Changed += (_, args) => moved = args;

        await page.MoveUpCommand.ExecuteAsync(page.Rows[1]);

        CollectionAssert.AreEqual(new[] { "prefer 10 wifi", "prefer 20 eth" }, _gateway.AdapterChanges);
        Assert.AreEqual(("wifi", "Wi-Fi: Preferred, 1st"), moved);
        Assert.IsFalse(await page.MoveAsync(page.Rows[0], -1));
    }

    [TestMethod]
    public async Task A_move_renumbers_priorities_set_elsewhere_to_steps_of_ten()
    {
        var adapters = Sample();
        adapters[0].Rule = Prefer(1);
        adapters[1].Rule = Prefer(2);
        var page = Page(adapters);

        await page.MoveDownCommand.ExecuteAsync(page.Rows[0]);

        CollectionAssert.AreEqual(new[] { "prefer 10 wifi", "prefer 20 eth" }, _gateway.AdapterChanges);
    }

    [TestMethod]
    public async Task A_move_refused_halfway_stops_and_says_why()
    {
        _gateway.AdapterRefusal = Bundles.AgentError(new AgentError { Busy = new() });
        _gateway.AdapterRefuseAfter = 1;
        var page = Page(Sample());
        var moved = false;
        page.Changed += (_, _) => moved = true;

        await page.MoveDownCommand.ExecuteAsync(page.Rows[0]);

        Assert.AreEqual(2, _gateway.AdapterChanges.Count);
        Assert.IsFalse(moved);
        Assert.IsTrue(page.HasError);
        Assert.IsFalse(page.IsBusy);
    }

    [TestMethod]
    public void Ordinals_read_as_english_places()
    {
        CollectionAssert.AreEqual(
            new[] { "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "102nd" },
            new[] { 1, 2, 3, 4, 11, 12, 13, 21, 102 }.Select(AdapterText.Ordinal).ToList());
    }

    [TestMethod]
    public void Status_names_the_carrier_and_what_it_carries()
    {
        var model = Status(WithAdapters(Statuses.Connected(), Sample()));

        Assert.IsTrue(model.IsNetworkRowVisible);
        Assert.AreEqual("Ethernet", model.NetworkName);
        Assert.AreEqual("Carries the tunnel and direct traffic", model.NetworkDetail);
        Assert.IsFalse(model.HasNetworkWarning);
        Assert.IsFalse(model.HasNetworkEnforcement);
    }

    [TestMethod]
    public void Status_says_when_the_preferred_adapter_is_passed_over()
    {
        var model = Status(WithAdapters(Statuses.Connected(), Sample(failover: true)));

        Assert.AreEqual("Wi-Fi", model.NetworkName);
        Assert.AreEqual("Tunnel on Wi-Fi, direct traffic on Ethernet", model.NetworkDetail);
        Assert.AreEqual(
            "Ethernet is preferred, but the server did not answer through it",
            model.NetworkWarning);
    }

    [TestMethod]
    public void Status_hides_the_row_without_adapters_and_flags_none_usable()
    {
        Assert.IsFalse(Status(Statuses.Connected()).IsNetworkRowVisible);

        var none = Status(WithAdapters(
            Statuses.Off(),
            [Adapter("eth", "Ethernet", AdapterKind.Wired, skipped: AdapterSkip.LinkDown)],
            AdapterEnforcement.BestEffort));
        Assert.IsTrue(none.IsNetworkDown);
        Assert.AreEqual("No adapter can reach the network", none.NetworkName);
        Assert.AreEqual("Adapter rules are best-effort on this device", none.NetworkEnforcement);

        var ready = Status(WithAdapters(
            Statuses.Off(),
            [Adapter("eth", "Ethernet", AdapterKind.Wired)]));
        Assert.IsFalse(ready.IsNetworkDown);
        Assert.AreEqual("Ready for when you connect", ready.NetworkDetail);
    }
}
