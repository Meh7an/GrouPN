using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;
using Entry = GrouPN.Agent.V1.Device;

namespace GrouPN.ViewModels.Tests;

/// <summary>The peers of two hubs in one list: home (selected) and office.</summary>
[TestClass]
public sealed class DevicesTests
{
    private readonly FakeGateway _gateway = new();
    private readonly ManualDelay _delay = new();
    private readonly List<string> _announced = [];

    // What the agent answers.

    private static Presence Online() => SampleLan.Online(SampleLan.At(9, 29, 30));

    private static DeviceAddress Place(
        string hub,
        string name,
        int host,
        Presence? presence,
        params string[] subnets) =>
        new()
        {
            Hub = hub,
            Peer = new GrouPN.Agent.V1.Peer
            {
                Name = name,
                Host = new OverlayHost
                {
                    Address = $"10.{(hub == SampleHubs.Home ? 66 : 67)}.0.{host}",
                },
                Subnets = { subnets },
            },
            Presence = presence,
        };

    private static DeviceAddress AtHome(string name, int host, params string[] subnets) =>
        Place(SampleHubs.Home, name, host, Online(), subnets);

    private static DeviceAddress AtOffice(string name, int host) =>
        Place(SampleHubs.Office, name, host, Online());

    private static Entry Listed(Presence? presence, params DeviceAddress[] places) =>
        new()
        {
            Name = places[0].Peer.Name,
            Kind = DeviceKind.Node,
            Presence = presence,
            Addresses = { places },
        };

    private static Entry Phone(params DeviceAddress[] places)
    {
        var phone = Listed(Online(), places);
        phone.Name = "phone-05";
        phone.Kind = DeviceKind.App;
        foreach (var place in phone.Addresses)
        {
            place.Peer.GroupnApp = true;
        }
        return phone;
    }

    private static DeviceList ListOf(HubListing home, HubListing office, params Entry[] devices) =>
        new()
        {
            Hubs =
            {
                new ListedHub { Id = SampleHubs.Home, Name = "home", Listing = home },
                new ListedHub { Id = SampleHubs.Office, Name = "office", Listing = office },
            },
            Devices = { devices },
        };

    private static Entry Build() => Listed(Online(), AtOffice("build-01", 15));

    private static DeviceList Both() =>
        ListOf(
            HubListing.Current,
            HubListing.Current,
            Build(),
            Listed(Online(), AtHome("desk-01", 22)),
            Listed(Online(), AtOffice("desk-01", 22)),
            Listed(Online(), AtHome("nas-04", 24, "192.168.50.0/24"), AtOffice("nas-04", 40)),
            Phone(AtHome("phone-05", 26), AtOffice("work-phone", 42)));

    // The model.

    private void Answer(DeviceList list) =>
        _gateway.DevicesReply = () =>
            Task.FromResult(new ListDevicesResponse { Devices = list });

    private LanViewModel Model(DeviceList list, AgentStatus? status = null)
    {
        Answer(list);
        var model = new LanViewModel(
            _gateway,
            new FakeClipboard(),
            new FakeLauncher(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        model.Announced += (_, text) => _announced.Add(text);
        model.Apply(status ?? SampleHubs.Three());
        model.SetActive(true);
        return model;
    }

    private static PeerDetailViewModel Open(LanViewModel model, string name) =>
        model.OpenDetail(model.Peers.Rows.First(row => row.Name == name));

    private static string Line(PeerRow row) => string.Join(' ', row.Line.Split((char[]?)null));

    [TestMethod]
    public void Two_hubs_list_every_device_once_with_its_addresses()
    {
        var model = Model(Both());
        var rows = model.Peers.Rows;

        CollectionAssert.AreEqual(
            new[] { "build-01", "desk-01", "desk-01", "nas-04", "phone-05" },
            rows.Select(row => row.Name).ToList());
        Assert.AreEqual("5 peers on 2 hubs · 5 online", model.Peers.CountLine);
        Assert.AreEqual("Manage hubs", model.HubsLink);
        Assert.IsEmpty(model.Peers.Notices);
        Assert.AreEqual(
            "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24 on home, 10.67.0.40 on office",
            rows[3].AccessibleName);
        Assert.AreEqual("Node · Online · 2 services", Line(rows[1]));
        Assert.AreEqual("Node · Online", Line(rows[2]), "home's desk-01 has the services");
        Assert.AreEqual(
            "nas-04 · Online · 10.66.0.24 on home",
            model.TrayPeers.Items[3].Label);
    }

    [TestMethod]
    public void A_row_shows_two_addresses_and_counts_the_rest()
    {
        var many = Listed(
            Online(), AtHome("nas-04", 24), AtOffice("nas-04", 40), AtOffice("nas-04", 41));

        var row = Model(ListOf(HubListing.Current, HubListing.Current, many)).Peers.Rows[0];

        Assert.HasCount(2, row.Addresses);
        Assert.AreEqual("1 more", row.More);
        Assert.EndsWith(", 1 more address", row.AccessibleName);
    }

    [TestMethod]
    public void Search_finds_every_name_address_and_hub()
    {
        var model = Model(Both());

        model.Peers.Query = "WORK";
        Assert.AreEqual("phone-05", model.Peers.Rows.Single().Name);
        model.Peers.Query = "10.67.0.4";
        Assert.HasCount(2, model.Peers.Rows);
        model.Peers.Query = "office";
        Assert.HasCount(4, model.Peers.Rows);
    }

    [TestMethod]
    public void A_device_on_two_hubs_has_an_entry_per_address()
    {
        var status = SampleHubs.Three();
        SampleHubs.Of(status, SampleHubs.Home).LanDirect =
            new HubLanDirect { Peers = { "10.66.0.24" } };
        var model = Model(Both(), status);

        var nas = Open(model, "nas-04");

        Assert.AreEqual("Node · Online", nas.Subtitle);
        Assert.AreEqual(
            new AddressEntry(
                "On home",
                "10.66.0.24",
                "Online · Local network, encrypted",
                "Copy 10.66.0.24, On home",
                true),
            nas.Entries[0]);
        Assert.AreEqual(
            new AddressEntry(
                "On office",
                "10.67.0.40",
                "Online · Through office",
                "Copy 10.67.0.40, On office",
                false),
            nas.Entries[1]);
        Assert.AreEqual("Published subnet on home", nas.Subnets.Single().Label);
        Assert.IsFalse(nas.IsSubnetsSectionVisible);
        Assert.AreEqual("Services on home", nas.ServicesTitle);
        Assert.HasCount(3, nas.Services);

        var phone = Open(model, "phone-05");
        Assert.AreEqual("On office, as work-phone", phone.Entries[1].Label);
        Assert.IsFalse(phone.IsPhoneNoteVisible);
        Assert.IsFalse(phone.IsServicesTitleVisible);

        var build = Open(model, "build-01");
        Assert.AreEqual("Services", build.ServicesTitle);
        Assert.AreEqual("Services show for the selected hub, home.", build.ServicesNote);
        Assert.IsFalse(build.IsServicesVisible);
    }

    [TestMethod]
    public void An_open_page_follows_its_device_when_the_first_address_changes()
    {
        var model = Model(Both());
        var page = Open(model, "phone-05");
        Assert.AreEqual("10.66.0.26", page.Entries[0].Address);

        var offline = SampleLan.Offline(SampleLan.At(7, 30));
        Answer(ListOf(
            HubListing.Current,
            HubListing.Current,
            Phone(
                AtOffice("work-phone", 42),
                Place(SampleHubs.Home, "phone-05", 26, offline))));
        model.RefreshCommand.Execute(null);

        Assert.IsFalse(page.IsGone);
        Assert.AreEqual("phone-05", page.Name);
        Assert.AreEqual("10.67.0.42", page.Entries[0].Address);
        Assert.AreEqual("Last seen 2 h ago", page.Entries[1].State);
        Assert.AreEqual("10.67.0.42", model.TrayPeers.Items[0].Address);
    }

    [TestMethod]
    public void A_hub_that_stops_answering_leaves_its_peers_unknown_and_is_said_once()
    {
        var model = Model(Both());
        Answer(ListOf(
            HubListing.Current,
            HubListing.LastKnown,
            Listed(
                Online(), AtHome("nas-04", 24), Place(SampleHubs.Office, "nas-04", 40, null)),
            Listed(null, Place(SampleHubs.Office, "build-01", 15, null))));

        model.RefreshCommand.Execute(null);

        Assert.IsTrue(model.Peers.Rows[1].IsUnknown);
        Assert.AreEqual("Node · Unknown", Line(model.Peers.Rows[1]));
        Assert.AreEqual("2 peers on 2 hubs · 1 online", model.Peers.CountLine);
        Assert.AreEqual(
            new HubNotice(
                "office can't be reached",
                "Its peers show as Unknown until it answers.",
                true),
            model.Peers.Notices.Single());
        Assert.AreEqual(
            "Unknown · office can't be reached",
            Open(model, "nas-04").Entries[1].State);
        model.RefreshCommand.Execute(null);
        CollectionAssert.AreEqual(new[] { "office can't be reached" }, _announced);
    }

    [TestMethod]
    public void A_hub_that_never_answered_leaves_the_other_unnamed_beside_addresses()
    {
        var model = Model(ListOf(
            HubListing.Current,
            HubListing.Unanswered,
            Listed(Online(), AtHome("desk-01", 22))));

        Assert.AreEqual("1 peer on home · 1 online", model.Peers.CountLine);
        Assert.IsFalse(model.Peers.Rows[0].Addresses[0].HasHub);
        Assert.AreEqual(
            "Its peers show once it answers.",
            model.Peers.Notices.Single().Body);
    }

    [TestMethod]
    public void The_internet_profile_leaves_the_other_hubs_peers_listed()
    {
        var status = SampleHubs.Three();
        status.Connection.Connected.Selection.Profile = Profile.Internet;
        SampleHubs.Of(status, SampleHubs.Home).Connection = status.Connection.Clone();

        var model = Model(ListOf(HubListing.Unused, HubListing.Current, Build()), status);

        Assert.IsTrue(model.IsPeersReady);
        Assert.AreEqual(LanState.InternetProfile, model.State);
        Assert.AreEqual("1 peer on office · 1 online", model.Peers.CountLine);
        Assert.AreEqual("home's peers aren't listed", model.Peers.Notices.Single().Title);
        Assert.IsFalse(model.Peers.Notices.Single().IsWarning);
        Assert.AreEqual(0, _gateway.PeerReads);
    }

    [TestMethod]
    public void Disconnecting_the_other_hub_leaves_the_selected_ones_peers()
    {
        var model = Model(Both());
        var build = Open(model, "build-01");

        model.Apply(SampleHubs.Three(office: SampleHubs.IsOff()));

        Assert.AreEqual("5 peers on home · 4 online", model.Peers.CountLine);
        Assert.AreEqual("Change hub", model.HubsLink);
        Assert.IsTrue(build.IsGone);
        Assert.AreEqual(
            "build-01 is no longer on the peers list. Its hub may be disconnected, or an admin "
            + "may have changed its address or removed it.",
            build.GoneText);

        model.Apply(SampleHubs.Three());
        Assert.IsFalse(build.IsGone, "the hub is back, and the page with it");
    }

    [TestMethod]
    public void The_other_hubs_peers_show_while_the_selected_one_is_off()
    {
        var model = Model(Both());
        var office = ListOf(HubListing.Current, HubListing.Current, Build());
        office.Hubs.RemoveAt(0);
        Answer(office);

        model.Apply(SampleHubs.On(Statuses.Off()));

        Assert.AreEqual("1 peer on office · 1 online", model.Peers.CountLine);
        Assert.IsEmpty(model.Peers.Notices);
        Assert.AreEqual(LanState.NotConnected, model.State);

        model.Apply(SampleHubs.Three());

        Assert.AreEqual(
            LanState.Ready, model.State, "read at once, not with the next regular read");
    }

    [TestMethod]
    public async Task A_change_of_a_hub_is_read_at_once_and_an_answer_from_before_it_is_dropped()
    {
        var model = Model(Both());
        var late = new TaskCompletionSource<ListDevicesResponse>();
        _gateway.DevicesReply = () => late.Task;
        model.RefreshCommand.Execute(null);
        Answer(ListOf(
            HubListing.Current,
            HubListing.LastKnown,
            Listed(Online(), AtHome("desk-01", 22))));

        model.Apply(SampleHubs.Three(office: SampleHubs.Lost()));

        Assert.HasCount(1, model.Peers.Rows);
        late.SetResult(new ListDevicesResponse { Devices = Both() });
        await Task.Delay(50);
        Assert.HasCount(1, model.Peers.Rows);
        Assert.IsEmpty(_announced, "the status says a hub that is down");
    }

    [TestMethod]
    public void An_older_agent_shows_the_selected_hubs_list()
    {
        var model = Model(Both());
        _gateway.DevicesReply = () =>
            Task.FromException<ListDevicesResponse>(new AgentOutdatedException("", null));

        model.RefreshCommand.Execute(null);

        Assert.AreEqual("5 peers on home · 4 online", model.Peers.CountLine);
        Assert.IsFalse(model.Peers.Rows[0].Addresses[0].HasHub);
        Assert.AreEqual("Change hub", model.HubsLink);
    }

    [TestMethod]
    public void A_failed_read_keeps_the_list_under_a_banner()
    {
        var model = Model(Both());
        _gateway.DevicesReply = () =>
            Task.FromException<ListDevicesResponse>(new AgentUnavailableException("", null));

        model.RefreshCommand.Execute(null);

        Assert.HasCount(5, model.Peers.Rows);
        Assert.AreEqual("Can't reach the GrouPN service.", model.StalePeersError);
        Assert.IsFalse(model.HasStaleError, "the services were read");
    }
}
