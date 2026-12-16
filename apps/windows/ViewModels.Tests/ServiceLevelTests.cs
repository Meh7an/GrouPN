using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Lan;
using GrouPN.ViewModels.Local;
using GrouPN.ViewModels.Status;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class ServiceLevelTests
{
    private readonly FakeGateway _gateway = new();

    /// <summary>The sample services: Remote desktop set to Full here, File share announced at Internet.</summary>
    private static ServiceList Levels(Google.Protobuf.WellKnownTypes.Timestamp? asOf = null)
    {
        var list = SampleLan.Services();
        foreach (var entry in list.Services)
        {
            entry.AnnouncedLevel = AccessLevel.Lan;
            entry.EffectiveLevel = AccessLevel.Lan;
        }
        var desktop = list.Services.Single(entry => entry.Service.Port == 3389);
        desktop.LocalLevel = AccessLevel.Full;
        desktop.EffectiveLevel = AccessLevel.Full;
        var share = list.Services.Single(entry => entry.Service.Port == 445);
        share.AnnouncedLevel = AccessLevel.Internet;
        share.EffectiveLevel = AccessLevel.Internet;
        list.AsOf = asOf;
        return list;
    }

    private LanViewModel Lan(AgentStatus status)
    {
        var model = new LanViewModel(
            _gateway,
            new FakeClipboard(),
            new FakeLauncher(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            new ManualDelay().Wait);
        model.Apply(status);
        model.SetActive(true);
        return model;
    }

    private static ServiceRow Row(LanViewModel model, uint port) =>
        model.Services.Groups
            .SelectMany(group => group.Rows)
            .Single(row => row.Port == port);

    private static AgentStatus Internet() =>
        Statuses.Selecting(Statuses.Connected(), Profile.Internet, Exit.Reality);

    [TestMethod]
    public void Each_row_says_its_level_and_who_set_it()
    {
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = Levels() });

        var model = Lan(Statuses.Connected());

        var desktop = Row(model, 3389);
        Assert.AreEqual("Access: always, even while GrouPN is off · set by you", desktop.AccessLine);
        Assert.AreEqual(LevelText.FullIndex, desktop.LevelIndex);
        Assert.AreEqual("desk-01's choice: follows the profile", desktop.DefaultChoice);
        Assert.AreEqual("More for Remote desktop", desktop.MoreName);
        var share = Row(model, 445);
        Assert.AreEqual("Access: also in the Internet profile", share.AccessLine);
        Assert.AreEqual(LevelText.DefaultIndex, share.LevelIndex);
        Assert.AreEqual("nas-04's choice: also in the Internet profile", share.DefaultChoice);
    }

    [TestMethod]
    public async Task A_menu_choice_sets_or_clears_this_devices_level_then_reads_again()
    {
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = Levels() });
        var model = Lan(Statuses.Connected());
        var reads = _gateway.ServiceReads;

        await model.SetLevelAsync(Row(model, 22), LevelText.InternetIndex);
        await model.SetLevelAsync(Row(model, 3389), LevelText.DefaultIndex);
        await model.SetLevelAsync(Row(model, 445), LevelText.DefaultIndex);

        CollectionAssert.AreEqual(
            new (string, uint, AccessLevel?)[]
            {
                ("desk-01", 22u, AccessLevel.Internet),
                ("desk-01", 3389u, null),
            },
            _gateway.LevelsSet);
        Assert.AreEqual(reads + 2, _gateway.ServiceReads);
    }

    [TestMethod]
    public async Task A_refused_level_says_why_and_reads_nothing()
    {
        _gateway.LevelRefusal = Bundles.AgentError(new AgentError
        {
            ServiceNotFound = new AgentError.Types.ServiceNotFound { Peer = "desk-01" },
        });
        var model = Lan(Statuses.Connected());
        var reads = _gateway.ServiceReads;

        await model.SetLevelAsync(Row(model, 22), LevelText.FullIndex);

        StringAssert.StartsWith(model.LevelError, "desk-01 no longer announces this service.");
        Assert.AreEqual(reads, _gateway.ServiceReads);
        Assert.IsFalse(model.IsChangingLevel);
    }

    [TestMethod]
    public void The_internet_profile_shows_the_saved_list_with_what_stays_reachable()
    {
        var live = Lan(Statuses.Connected());
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = Levels(SampleLan.At(9, 14)) });

        live.Apply(Internet());

        Assert.AreEqual(LanState.InternetProfile, live.State);
        Assert.IsTrue(live.Services.IsSavedList);
        Assert.IsTrue(live.Services.IsListVisible);
        Assert.IsFalse(live.Services.IsMessageVisible);
        Assert.AreEqual(
            "Internet profile. Only services set to also in the Internet profile, or always, "
                + "are reachable now. List as of 09:14.",
            live.SavedNote);
        var desktop = Row(live, 3389);
        Assert.AreEqual("TCP 3389 · Kept reachable", desktop.Detail);
        Assert.AreEqual(ServiceAction.Copy, desktop.Action);
        Assert.AreEqual("10.66.0.22:3389", desktop.Endpoint);
        Assert.AreEqual("TCP 445 · Kept reachable", Row(live, 445).Detail);
        var ssh = Row(live, 22);
        Assert.AreEqual("TCP 22 · Not in this profile", ssh.Detail);
        Assert.IsFalse(ssh.HasAction);
        Assert.AreEqual(0, live.Peers.Rows.Count);
    }

    [TestMethod]
    public void Off_keeps_only_full_services_and_never_copies_without_an_address()
    {
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = Levels() });

        var model = Lan(Statuses.Off());

        Assert.AreEqual(
            "Off. Only services set to always, even while GrouPN is off, are reachable now.",
            model.SavedNote);
        var desktop = Row(model, 3389);
        Assert.AreEqual("TCP 3389 · Kept reachable", desktop.Detail);
        Assert.AreEqual(ServiceAction.None, desktop.Action);
        Assert.AreEqual("TCP 445 · Not while GrouPN is off", Row(model, 445).Detail);
        Assert.AreEqual(0, _gateway.PeerReads);
    }

    [TestMethod]
    public void Status_off_with_kept_services_says_so()
    {
        var status = Statuses.Off();
        status.ServicesKept = 1;
        status.Routes.Internet = RouteState.Direct;

        var model = StatusModel(status);

        Assert.AreEqual(HeroState.OffRules, model.HeroState);
        Assert.AreEqual("Off · 1 service kept", model.Title);
        Assert.AreEqual("Kept services still use the VPN", model.Subtitle);
        CollectionAssert.AreEqual(
            new[] { "1 kept service · through the VPN", "Everything else · direct" },
            model.Routes.Select(line => line.Label).ToList());
        Assert.IsTrue(model.IsKeptRowVisible);
        Assert.AreEqual("1 service kept while off", model.KeptSummary);
        Assert.AreEqual(TrayMark.OffRules, model.TrayMark);
    }

    [TestMethod]
    public void Status_off_with_rules_and_kept_services_names_both()
    {
        var status = Statuses.Off(always: 3);
        status.ServicesKept = 2;

        var model = StatusModel(status);

        Assert.AreEqual("Off · 3 rules active", model.Title);
        Assert.AreEqual("Always rules and 2 kept services still use the VPN", model.Subtitle);
        Assert.AreEqual("2 services kept while off", model.KeptSummary);
    }

    [TestMethod]
    public void Status_in_the_internet_profile_counts_kept_services()
    {
        var status = Internet();
        status.ServicesKept = 1;

        var model = StatusModel(status);

        Assert.AreEqual("1 service kept in the Internet profile", model.KeptSummary);
        Assert.IsTrue(model.Routes.Any(line => line.Label == "1 kept service · through the VPN"));
    }

    [TestMethod]
    public async Task This_devices_service_dialog_keeps_and_sets_its_level()
    {
        var full = new LocalService
        {
            Service = new ServiceSpec
            {
                Name = "Game server",
                Transport = Transport.Udp,
                Port = 27015,
                Level = AccessLevel.Full,
            },
            Announced = true,
        };
        _gateway.LocalReply = () => Task.FromResult(new ListLocalServicesResponse
        {
            Services = new LocalServiceList { Services = { full } },
        });
        var local = new LocalServicesViewModel(_gateway);
        await local.LoadCommand.ExecuteAsync(null);

        var editing = local.CreateEditor(local.Rows[0]);
        Assert.AreEqual(2, editing.LevelIndex);
        editing.Name = "Game server 2";
        Assert.IsTrue(await local.SaveEditorAsync(editing, local.Rows[0]));
        Assert.AreEqual(AccessLevel.Full, _gateway.LocalSaves[^1][0].Service.Level);

        var adding = local.CreateEditor(null);
        CollectionAssert.AreEqual(
            new[]
            {
                "Follows their profile",
                "Also in their Internet profile",
                "Always, even while their GrouPN is off",
            },
            adding.LevelNames.ToList());
        Assert.AreEqual(0, adding.LevelIndex);
        adding.Name = "Printer";
        adding.Port = "631";
        adding.LevelIndex = 1;
        Assert.IsTrue(await local.SaveEditorAsync(adding, null));
        Assert.AreEqual(AccessLevel.Internet, _gateway.LocalSaves[^1][1].Service.Level);
    }

    private StatusViewModel StatusModel(AgentStatus status)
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
}
