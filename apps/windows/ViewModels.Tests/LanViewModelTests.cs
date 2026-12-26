using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class LanViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly ManualDelay _delay = new();
    private readonly FakeClipboard _clipboard = new();
    private readonly FakeLauncher _launcher = new();

    private LanViewModel Model(AgentStatus status, bool active = true)
    {
        var model = new LanViewModel(
            _gateway,
            _clipboard,
            _launcher,
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);
        model.Apply(status);
        model.SetActive(active);
        return model;
    }

    private static Error Refusal(AgentError error) => Bundles.AgentError(error);

    private static ServiceRow Row(LanViewModel model, uint port) =>
        model.Services.Groups
            .SelectMany(group => group.Rows)
            .Single(row => row.Endpoint.EndsWith($":{port}", StringComparison.Ordinal));

    [TestMethod]
    public void Peers_list_others_online_first_with_the_designs_lines()
    {
        var model = Model(Statuses.Connected());

        Assert.AreEqual(LanState.Ready, model.State);
        Assert.AreEqual("5 peers · 4 online", model.Peers.CountLine);
        CollectionAssert.AreEqual(
            new[] { "desk-01", "laptop-02", "nas-04", "phone-05", "phone-03" },
            model.Peers.Rows.Select(row => row.Name).ToList());
        var nas = model.Peers.Rows[2];
        Assert.AreEqual("Node · Online · 1 subnet · 3 services", Line(nas));
        Assert.AreEqual(new RowAddress("10.66.0.24", ""), nas.Addresses.Single());
        Assert.AreEqual(
            "nas-04, Node, Online, 1 subnet, 3 services, 10.66.0.24",
            nas.AccessibleName);
        Assert.AreEqual("Phone · Last seen 2 h ago", Line(model.Peers.Rows[4]));
        Assert.IsFalse(model.Peers.Rows[4].IsOnline);
        Assert.AreEqual("Node · Online", Line(model.Peers.Rows[1]));
    }

    /// <summary>A row's line with ordinary spaces.</summary>
    private static string Line(PeerRow row) => string.Join(' ', row.Line.Split((char[]?)null));

    /// <summary>
    /// Connected to home alone, which reaches the peers at these addresses over the local
    /// network.
    /// </summary>
    private static AgentStatus Local(params string[] addresses)
    {
        var status = SampleHubs.One();
        var part = new HubLanDirect { Offer = LanDirectOffer.Offered };
        part.Peers.Add(addresses);
        status.Profiles[0].LanDirect = part;
        return status;
    }

    [TestMethod]
    public void A_rows_line_wraps_only_after_a_separator()
    {
        var pieces = Model(Statuses.Connected()).Peers.Rows[2].Line.Split(' ');

        Assert.HasCount(4, pieces);
        Assert.IsTrue(pieces[..3].All(piece => piece.EndsWith('·')));
    }

    [TestMethod]
    public void A_peer_on_the_local_network_says_so_everywhere_as_the_status_changes()
    {
        var model = Model(Statuses.Connected());
        model.OpenDetail(model.Peers.Rows[2]);
        Assert.IsFalse(model.Detail!.HasPath, "no hub is named");

        model.Apply(Local("10.66.0.24", "10.66.0.26"));

        var nas = model.Peers.Rows[2];
        model.OpenDetail(nas);
        Assert.AreEqual("Node · Online · Local network · 1 subnet · 3 services", Line(nas));
        Assert.AreEqual(
            "nas-04, Node, Online, Local network, 1 subnet, 3 services, 10.66.0.24",
            nas.AccessibleName);
        Assert.AreEqual("Node · Online", Line(model.Peers.Rows[1]));
        Assert.AreEqual(
            "nas-04 · Online · Local network · 10.66.0.24",
            model.TrayPeers.Items[2].Label);
        Assert.AreEqual("Local network, encrypted", model.Detail.Path);

        model.Apply(Local());

        Assert.AreEqual("Through home", model.Detail.Path);
        Assert.AreEqual("Node · Online · 1 subnet · 3 services", Line(model.Peers.Rows[2]));
    }

    [TestMethod]
    public void A_peer_the_list_has_as_offline_is_not_on_the_local_network()
    {
        var model = Model(Statuses.Connected());

        model.Apply(Local("10.66.0.25"));
        model.OpenDetail(model.Peers.Rows[4]);

        Assert.AreEqual("Phone · Last seen 2 h ago", Line(model.Peers.Rows[4]));
        Assert.AreEqual(
            "phone-03 · Last seen 2 h ago · 10.66.0.25",
            model.TrayPeers.Items[4].Label);
        Assert.AreEqual("Through home", model.Detail!.Path);
    }

    [TestMethod]
    public void Search_matches_a_name_or_an_address()
    {
        var model = Model(Statuses.Connected());

        model.Peers.Query = "PHONE";
        CollectionAssert.AreEqual(
            new[] { "phone-05", "phone-03" },
            model.Peers.Rows.Select(row => row.Name).ToList());

        model.Peers.Query = "0.24";
        Assert.AreEqual("nas-04", model.Peers.Rows.Single().Name);

        model.Peers.Query = "printer";
        Assert.IsTrue(model.Peers.IsNoMatch);
        Assert.AreEqual("No peers match printer.", model.Peers.NoMatchText);
        Assert.AreEqual("5 peers · 4 online", model.Peers.CountLine);
    }

    [TestMethod]
    public void A_lan_of_this_device_alone_shows_the_empty_pages()
    {
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse
        {
            Peers = new PeerList
            {
                Peers = { SampleLan.Peers().Peers.Single(p => p.Peer.Name == "laptop-07") },
            },
        });
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = new ServiceList() });

        var model = Model(Statuses.Connected());

        Assert.IsTrue(model.Peers.IsEmpty);
        Assert.IsFalse(model.Peers.IsNoMatch);
        Assert.AreEqual("0 peers · 0 online", model.Peers.CountLine);
        Assert.IsTrue(model.Services.IsEmpty);
        Assert.AreEqual(0, model.Services.Groups.Count);
    }

    [TestMethod]
    public void Services_group_by_peer_without_this_devices_own()
    {
        var model = Model(Statuses.Connected());

        Assert.AreEqual("All · 5", model.Services.AllLabel);
        Assert.AreEqual("Reachable · 3", model.Services.ReachableLabel);
        CollectionAssert.AreEqual(
            new[] { "desk-01 · 10.66.0.22", "nas-04 · 10.66.0.24" },
            model.Services.Groups.Select(group => group.Heading).ToList());
        CollectionAssert.AreEqual(
            new[] { "Remote desktop", "SSH" },
            model.Services.Groups[0].Rows.Select(row => row.Name).ToList());

        model.Services.FilterIndex = ServicesViewModel.ShowReachable;
        CollectionAssert.AreEqual(
            new[] { "Remote desktop", "SSH", "File share" },
            model.Services.Groups.SelectMany(group => group.Rows).Select(row => row.Name)
                .ToList());
    }

    [TestMethod]
    public void Each_service_row_says_its_state_and_offers_one_action()
    {
        var model = Model(Statuses.Connected());

        var share = Row(model, 445);
        Assert.AreEqual("TCP 445 · Reachable", share.Detail);
        Assert.AreEqual(ServiceAction.Copy, share.Action);
        Assert.AreEqual("Copy", share.ActionLabel);
        Assert.AreEqual("Copy 10.66.0.24:445", share.ActionName);
        Assert.IsNull(share.Note);

        var photos = Row(model, 8080);
        Assert.AreEqual("TCP 8080 · Not reachable", photos.Detail);
        Assert.AreEqual("No answer at 09:02", photos.Note);
        Assert.AreEqual(ServiceAction.CheckAgain, photos.Action);
        Assert.AreEqual("Check Photos web app again", photos.ActionName);
        Assert.AreEqual(new Uri("http://10.66.0.24:8080/"), photos.Link);
        Assert.AreEqual(
            "Photos web app, TCP 8080, Not reachable, No answer at 09:02, "
                + "Access: follows the profile",
            photos.AccessibleName);

        var media = Row(model, 8096);
        Assert.AreEqual("TCP 8096 · Checking…", media.Detail);
        Assert.AreEqual(ServiceAction.Copy, media.Action);
    }

    [TestMethod]
    public void Only_tcp_services_on_web_ports_get_a_browser_link()
    {
        static ServiceSpec Spec(Transport transport, uint port) =>
            new() { Name = "Web", Transport = transport, Port = port };

        Assert.AreEqual(
            new Uri("http://10.66.0.24:8080/"),
            LanText.WebLink(Spec(Transport.Tcp, 8080), "10.66.0.24"));
        Assert.AreEqual(
            new Uri("http://10.66.0.24/"),
            LanText.WebLink(Spec(Transport.Tcp, 80), "10.66.0.24"));
        Assert.AreEqual(
            new Uri("https://10.66.0.24/"),
            LanText.WebLink(Spec(Transport.Tcp, 443), "10.66.0.24"));
        Assert.AreEqual(
            new Uri("https://10.66.0.24:8443/"),
            LanText.WebLink(Spec(Transport.Tcp, 8443), "10.66.0.24"));
        Assert.IsNull(LanText.WebLink(Spec(Transport.Tcp, 22), "10.66.0.24"));
        Assert.IsNull(LanText.WebLink(Spec(Transport.Udp, 8080), "10.66.0.24"));
    }

    [TestMethod]
    public void A_reachable_web_service_opens_in_the_browser()
    {
        var services = SampleLan.Services();
        services.Services[1].Reachability = SampleLan.Reachable();
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = services });
        var model = Model(Statuses.Connected());

        var photos = Row(model, 8080);
        Assert.AreEqual(ServiceAction.Open, photos.Action);
        Assert.AreEqual("Open in browser", photos.ActionLabel);
        model.ServiceActionCommand.Execute(photos);

        CollectionAssert.AreEqual(new[] { new Uri("http://10.66.0.24:8080/") }, _launcher.Opened);
        Assert.IsNull(model.Notice);
    }

    [TestMethod]
    public void A_link_nothing_opens_says_so()
    {
        _launcher.Succeeds = false;
        var model = Model(Statuses.Connected());

        model.OpenServiceCommand.Execute(Row(model, 8080));

        Assert.AreEqual("Couldn't open http://10.66.0.24:8080/.", model.Notice);
    }

    [TestMethod]
    public async Task Copy_puts_the_address_and_port_on_the_clipboard_for_a_moment()
    {
        var model = Model(Statuses.Connected(), active: false);
        model.RefreshCommand.Execute(null);

        model.ServiceActionCommand.Execute(Row(model, 445));

        Assert.AreEqual("10.66.0.24:445", _clipboard.Text);
        Assert.AreEqual("Copied 10.66.0.24:445", model.Notice);
        Assert.IsTrue(model.HasNotice);
        _delay.ReleaseAll();
        await Wait.Until(() => model.Notice is null);

        model.CopyAddressCommand.Execute("10.66.0.24");
        Assert.AreEqual("10.66.0.24", _clipboard.Text);
        Assert.AreEqual("Address copied", model.Notice);
    }

    [TestMethod]
    public void Check_again_reads_the_lists_now()
    {
        var model = Model(Statuses.Connected());
        Assert.AreEqual(1, _gateway.ServiceReads);

        model.ServiceActionCommand.Execute(Row(model, 8080));

        Assert.AreEqual(2, _gateway.ServiceReads);
        Assert.AreEqual(2, _gateway.PeerReads);
    }

    private static PeerDetailViewModel Open(LanViewModel model, string name) =>
        model.OpenDetail(model.Peers.Rows.Single(row => row.Name == name));

    [TestMethod]
    public void Two_peers_with_one_name_are_two_rows_and_open_their_own_pages()
    {
        var peers = SampleLan.Peers();
        peers.Peers.Add(SampleLan.Peer(
            "nas-04",
            DeviceKind.Node,
            40,
            SampleLan.Offline(null)));
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse { Peers = peers });

        var model = Model(Statuses.Connected());

        var twins = model.Peers.Rows.Where(row => row.Name == "nas-04").ToList();
        Assert.AreEqual(2, twins.Count);
        foreach (var twin in twins)
        {
            Assert.AreEqual(twin.Addresses[0].Address, model.OpenDetail(twin).Address);
        }
    }

    [TestMethod]
    public void A_peers_page_shows_presence_address_subnets_and_services()
    {
        var model = Model(Statuses.Connected());

        var nas = Open(model, "nas-04");

        Assert.AreEqual("Node · Online · seen 48 s ago", nas.Subtitle);
        Assert.AreEqual("10.66.0.24", nas.Address);
        Assert.IsFalse(nas.HasEntries);
        var subnets = nas.Subnets.Single();
        Assert.IsTrue(nas.IsSubnetsSectionVisible);
        CollectionAssert.AreEqual(new[] { "192.168.50.0/24" }, subnets.Subnets.ToList());
        Assert.AreEqual("Published subnet", subnets.Label);
        Assert.AreEqual("Devices on nas-04's network, reached through nas-04", subnets.Hint);
        Assert.AreEqual("Services", nas.ServicesTitle);
        CollectionAssert.AreEqual(
            new[] { "File share", "Photos web app", "Media server" },
            nas.Services.Select(row => row.Name).ToList());
        Assert.IsTrue(nas.IsServicesVisible);
        Assert.IsFalse(nas.IsPhoneNoteVisible);

        var laptop = Open(model, "laptop-02");
        Assert.AreEqual("Node · Online · seen 1 min ago", laptop.Subtitle);
        Assert.IsEmpty(laptop.Subnets);
        Assert.IsTrue(laptop.IsNoServicesVisible);
        Assert.AreEqual("laptop-02 announces no services.", laptop.NoServicesText);
    }

    [TestMethod]
    public void A_sing_box_phones_page_has_the_phone_note_instead_of_services()
    {
        var model = Model(Statuses.Connected());

        var phone = Open(model, "phone-03");

        Assert.AreEqual("Phone · Last seen 2 h ago", phone.Subtitle);
        Assert.IsTrue(phone.IsPhoneNoteVisible);
        Assert.IsFalse(phone.IsServicesVisible);
        Assert.IsFalse(phone.IsNoServicesVisible);
    }

    [TestMethod]
    public void A_phone_with_GrouPNs_app_has_no_note_and_only_the_services_it_announces()
    {
        var model = Model(Statuses.Connected());
        var phone = Open(model, "phone-05");
        Assert.IsFalse(phone.IsPhoneNoteVisible);
        Assert.IsFalse(phone.IsServicesVisible);

        var services = SampleLan.Services();
        services.Services[0].Peer = "phone-05";
        _gateway.ServicesReply = () =>
            Task.FromResult(new ListServicesResponse { Services = services });
        model.RefreshCommand.Execute(null);

        Assert.IsTrue(phone.IsServicesVisible);
        Assert.HasCount(1, phone.Services);
    }

    [TestMethod]
    public void A_peers_page_follows_each_read_and_says_when_it_is_gone()
    {
        var model = Model(Statuses.Connected(), active: false);
        model.RefreshCommand.Execute(null);
        var phone = Open(model, "phone-03");
        var peers = SampleLan.Peers();
        peers.Peers[1].Presence = SampleLan.Online(SampleLan.At(9, 29, 50));
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse { Peers = peers });

        model.RefreshCommand.Execute(null);

        Assert.AreEqual("Phone · Online · seen 10 s ago", phone.Subtitle);
        Assert.IsFalse(phone.IsGone);
        peers.Peers.RemoveAt(1);
        model.RefreshCommand.Execute(null);
        Assert.IsTrue(phone.IsGone);
        Assert.AreEqual(
            "phone-03 is no longer on the peers list. An admin may have changed its address or "
            + "removed it.",
            phone.GoneText);
    }

    [TestMethod]
    public async Task Lists_are_read_again_every_thirty_seconds_while_shown()
    {
        var model = Model(Statuses.Connected());
        Assert.AreEqual(1, _gateway.PeerReads);
        Assert.AreEqual(1, _delay.Pending);

        _delay.ReleaseAll();
        await Wait.Until(() => _gateway.PeerReads == 2 && _delay.Pending == 1);

        model.SetActive(false);
        Assert.AreEqual(0, _delay.Pending);
        _delay.ReleaseAll();
        Assert.AreEqual(2, _gateway.PeerReads);

        model.SetActive(true);
        Assert.AreEqual(3, _gateway.PeerReads);
    }

    [TestMethod]
    public void Nothing_is_read_while_no_lan_page_shows()
    {
        var model = Model(Statuses.Connected(), active: false);

        Assert.AreEqual(0, _gateway.PeerReads);
        Assert.AreEqual(LanState.Loading, model.State);
    }

    [TestMethod]
    public async Task The_tray_reads_the_lists_every_thirty_seconds_with_no_page_shown()
    {
        var model = Model(Statuses.Connected(), active: false);

        model.SetBackground(true);
        Assert.AreEqual(1, _gateway.PeerReads);
        Assert.AreEqual(1, _delay.Pending);
        _delay.ReleaseAll();
        await Wait.Until(() => _gateway.PeerReads == 2 && _delay.Pending == 1);

        // A page that opens reads now, and closing it leaves the tray's reads running.
        model.SetActive(true);
        Assert.AreEqual(3, _gateway.PeerReads);
        model.SetActive(false);
        Assert.AreEqual(1, _delay.Pending);

        model.SetBackground(false);
        Assert.AreEqual(0, _delay.Pending);
    }

    [TestMethod]
    public void The_tray_lists_peers_in_the_peers_order_and_each_copies_its_address()
    {
        var model = Model(Statuses.Connected(), active: false);
        model.SetBackground(true);

        var peers = model.TrayPeers;
        CollectionAssert.AreEqual(
            new[] { "desk-01", "laptop-02", "nas-04", "phone-05", "phone-03" },
            peers.Items.Select(peer => peer.Name).ToList());
        Assert.AreEqual("nas-04 · Online · 10.66.0.24", peers.Items[2].Label);
        Assert.AreEqual("phone-03 · Last seen 2 h ago · 10.66.0.25", peers.Items[4].Label);
        Assert.IsTrue(peers.Items.All(peer => peer.CanCopy));
        Assert.IsFalse(peers.HasMore);
        Assert.IsNull(peers.MoreLabel);

        model.CopyAddressCommand.Execute(peers.Items[2].Address);
        Assert.AreEqual("10.66.0.24", _clipboard.Text);
    }

    [TestMethod]
    public void The_tray_lists_ten_peers_and_offers_all_of_them()
    {
        var list = new PeerList
        {
            Peers = { SampleLan.Peers().Peers.Single(p => p.Peer.Name == "laptop-07") },
        };
        for (var number = 1; number <= 14; number++)
        {
            var presence = number % 2 == 0
                ? SampleLan.Online(SampleLan.At(9, 29))
                : SampleLan.Offline(SampleLan.At(8, 0));
            list.Peers.Add(SampleLan.Peer(
                $"peer-{number:D2}",
                DeviceKind.Node,
                (uint)(30 + number),
                presence));
        }
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse { Peers = list });

        var model = Model(Statuses.Connected(), active: false);
        model.SetBackground(true);

        CollectionAssert.AreEqual(
            new[]
            {
                "peer-02", "peer-04", "peer-06", "peer-08", "peer-10", "peer-12", "peer-14",
                "peer-01", "peer-03", "peer-05",
            },
            model.TrayPeers.Items.Select(peer => peer.Name).ToList());
        Assert.IsTrue(model.TrayPeers.HasMore);
        Assert.AreEqual("All 14 peers…", model.TrayPeers.MoreLabel);
    }

    [TestMethod]
    public void The_tray_drops_its_peers_when_the_vpn_goes_down()
    {
        var model = Model(Statuses.Connected(), active: false);
        model.SetBackground(true);
        Assert.AreEqual(5, model.TrayPeers.Items.Count);

        model.Apply(Statuses.Down());

        Assert.AreEqual(0, model.TrayPeers.Items.Count);
        Assert.IsFalse(model.TrayPeers.HasMore);
    }

    [TestMethod]
    public void Off_shows_the_not_connected_page_with_connect_and_reads_nothing()
    {
        var model = Model(Statuses.Off());

        Assert.AreEqual(LanState.NotConnected, model.State);
        Assert.AreEqual("Not connected", model.MessageTitle);
        Assert.AreEqual(
            "Peers and their services show while GrouPN is connected.",
            model.MessageBody);
        Assert.IsTrue(model.IsConnectVisible);
        Assert.IsTrue(model.IsMessageVisible);
        Assert.AreEqual(0, _gateway.PeerReads);

        model.Apply(Statuses.Connecting());
        Assert.IsFalse(model.IsConnectVisible);
        Assert.AreEqual("Peers and their services show once the tunnel is up.", model.MessageBody);

        model.Apply(Statuses.Connected());
        Assert.AreEqual(LanState.Ready, model.State);
        Assert.AreEqual(1, _gateway.PeerReads);
    }

    [TestMethod]
    public void Going_down_drops_the_lists_so_old_presence_never_shows()
    {
        var model = Model(Statuses.Connected());
        Assert.AreEqual(5, model.Peers.Rows.Count);

        model.Apply(Statuses.Down());

        Assert.AreEqual(LanState.NotConnected, model.State);
        Assert.AreEqual(
            "The VPN is down. Peers and their services show once it is back.",
            model.MessageBody);
        Assert.IsNull(model.Snapshot);
        Assert.AreEqual(0, model.Peers.Rows.Count);
        Assert.AreEqual(0, model.Services.Groups.Count);
    }

    [TestMethod]
    public void The_internet_profile_offers_switch_to_lan_and_reads_nothing()
    {
        var status = Statuses.Selecting(Statuses.Connected(), Profile.Internet, Exit.Reality);

        var model = Model(status);

        Assert.AreEqual(LanState.InternetProfile, model.State);
        Assert.AreEqual("LAN features are off in the Internet profile", model.MessageTitle);
        StringAssert.StartsWith(
            model.MessageBody,
            "This profile sends only internet traffic through GrouPN");
        Assert.IsTrue(model.IsSwitchToLanVisible);
        Assert.IsFalse(model.IsConnectVisible);
        Assert.AreEqual(0, _gateway.PeerReads);
    }

    [TestMethod]
    public void A_first_read_the_server_refuses_shows_why_with_try_again()
    {
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse
        {
            Error = Refusal(new AgentError { ServerUnreachable = new() }),
        });

        var model = Model(Statuses.Connected());

        Assert.AreEqual(LanState.Failed, model.State);
        Assert.AreEqual("Couldn't load peers", model.MessageTitle);
        Assert.AreEqual(
            "The server didn't answer. Check this device's internet connection.",
            model.MessageBody);
        Assert.IsTrue(model.IsTryAgainVisible);
        Assert.AreEqual(0, _gateway.ServiceReads);

        _gateway.PeersReply = () =>
            Task.FromResult(new ListPeersResponse { Peers = SampleLan.Peers() });
        model.RefreshCommand.Execute(null);
        Assert.AreEqual(LanState.Ready, model.State);
        Assert.IsNull(model.Error);
    }

    [TestMethod]
    public void A_later_failed_read_keeps_the_lists_with_a_banner()
    {
        var model = Model(Statuses.Connected());
        _gateway.ServicesReply = () =>
            Task.FromException<ListServicesResponse>(new AgentUnavailableException("gone", null));

        model.RefreshCommand.Execute(null);

        Assert.AreEqual(LanState.Ready, model.State);
        Assert.IsTrue(model.HasStaleError);
        Assert.AreEqual("Can't reach the GrouPN service.", model.Error);
        Assert.AreEqual(5, model.Peers.Rows.Count);
    }

    [TestMethod]
    public async Task An_answer_that_arrives_after_a_disconnect_is_dropped()
    {
        var held = new TaskCompletionSource<ListPeersResponse>();
        _gateway.PeersReply = () => held.Task;
        var model = Model(Statuses.Connected());
        Assert.IsTrue(model.IsRefreshing);

        model.Apply(Statuses.Off());
        held.SetResult(new ListPeersResponse { Peers = SampleLan.Peers() });
        await Wait.Until(() => !model.IsRefreshing);

        Assert.IsNull(model.Snapshot);
        Assert.AreEqual(LanState.NotConnected, model.State);
    }

    [TestMethod]
    public void Times_read_in_seconds_minutes_hours_then_a_date()
    {
        var text = new LanText(new FixedTime(), CultureInfo.InvariantCulture);

        Assert.AreEqual("0 s ago", text.Ago(SampleLan.At(9, 30, 5)));
        Assert.AreEqual("59 s ago", text.Ago(SampleLan.At(9, 29, 1)));
        Assert.AreEqual("5 min ago", text.Ago(SampleLan.At(9, 25)));
        Assert.AreEqual("23 h ago", text.Ago(SampleLan.At(9, 30).Minus(TimeSpan.FromHours(23))));
        Assert.AreEqual(
            "November 26",
            text.Ago(SampleLan.At(9, 30).Minus(TimeSpan.FromHours(48))));
        Assert.AreEqual(
            "Never seen",
            text.PresenceLine(SampleLan.Offline(null)));
    }
}

internal static class TimestampMath
{
    public static Google.Protobuf.WellKnownTypes.Timestamp Minus(
        this Google.Protobuf.WellKnownTypes.Timestamp at,
        TimeSpan span) =>
        Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(
            at.ToDateTimeOffset() - span);
}
