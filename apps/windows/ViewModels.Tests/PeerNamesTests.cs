using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;
using GrouPN.ViewModels.Agent;
using GrouPN.ViewModels.Lan;
using Entry = GrouPN.Agent.V1.Device;

namespace GrouPN.ViewModels.Tests;

/// <summary>The names of the peers of home (selected) and office.</summary>
[TestClass]
public sealed class PeerNamesTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeClipboard _clipboard = new();
    private readonly ManualDelay _delay = new();

    // What the agent answers.

    private static DeviceAddress Place(string hub, string name, int host) =>
        new()
        {
            Hub = hub,
            Peer = new GrouPN.Agent.V1.Peer
            {
                Name = name,
                Host = new OverlayHost { Address = AddressOf(hub, host) },
            },
            Presence = SampleLan.Online(SampleLan.At(9, 29, 30)),
        };

    private static string AddressOf(string hub, int host) =>
        $"10.{(hub == SampleHubs.Home ? 66 : 67)}.0.{host}";

    private static Entry Listed(params DeviceAddress[] places) =>
        new()
        {
            Name = places[0].Peer.Name,
            Kind = DeviceKind.Node,
            Presence = SampleLan.Online(SampleLan.At(9, 29, 30)),
            Addresses = { places },
        };

    private static DeviceList ListOf(params Entry[] devices) =>
        new()
        {
            Hubs =
            {
                new ListedHub
                {
                    Id = SampleHubs.Home, Name = "home", Listing = HubListing.Current,
                },
                new ListedHub
                {
                    Id = SampleHubs.Office, Name = "office", Listing = HubListing.Current,
                },
            },
            Devices = { devices },
        };

    private static DeviceList Both() =>
        ListOf(
            Listed(Place(SampleHubs.Office, "build-01", 15)),
            Listed(Place(SampleHubs.Home, "desk-01", 22)),
            Listed(Place(SampleHubs.Office, "desk-01", 22)),
            Listed(
                Place(SampleHubs.Home, "nas-04", 24), Place(SampleHubs.Office, "nas-04", 40)),
            Listed(
                Place(SampleHubs.Home, "phone-05", 26),
                Place(SampleHubs.Office, "work-phone", 42)));

    /// <summary>
    /// The peer at a hub's address by a name; <paramref name="isShort"/> when its short name leads
    /// to it.
    /// </summary>
    private static PeerNameEntry Name(
        string hub, string peer, int host, string? name = null, bool isShort = true) =>
        new()
        {
            Hub = hub,
            HubName = hub == SampleHubs.Home ? "home" : "office",
            Peer = peer,
            Name = name ?? peer,
            Address = AddressOf(hub, host),
            Active = true,
            Short = isShort,
        };

    private static PeerNameEntry AtHome(string peer, int host, string? name = null) =>
        Name(SampleHubs.Home, peer, host, name);

    private static PeerNameEntry AtOffice(
        string peer, int host, string? name = null, bool isShort = true) =>
        Name(SampleHubs.Office, peer, host, name, isShort);

    private static readonly string[] Eight =
        ["cache", "docs", "photos", "media", "backup", "print", "git", "web"];

    private static PeerNameEntry[] Sample() =>
    [
        AtHome("laptop-07", 21),
        AtHome("desk-01", 22),
        .. Eight.Select(name => AtHome("desk-01", 22, name)),
        AtHome("nas-04", 24),
        AtHome("nas-04", 24, "bank"),
        AtHome("nas-04", 24, "files"),
        AtHome("phone-05", 26),
        AtOffice("laptop-07", 21),
        AtOffice("build-01", 15),
        AtOffice("desk-01", 22, isShort: false),
        AtOffice("desk-01", 22, "workshop"),
        AtOffice("nas-04", 40),
        AtOffice("work-phone", 42),
    ];

    private static PeerNameList NamesOf(
        IEnumerable<PeerNameEntry> entries, NameSupport support = NameSupport.Short) =>
        new() { Zone = "groupn.internal", Support = support, Entries = { entries } };

    // The model.

    private void Answer(PeerNameList names) =>
        _gateway.NamesReply = () => Task.FromResult(new ListPeerNamesResponse { Names = names });

    private LanViewModel NewModel() =>
        new(
            _gateway,
            _clipboard,
            new FakeLauncher(),
            new FixedTime(),
            CultureInfo.InvariantCulture,
            _delay.Wait);

    private LanViewModel Model(PeerNameList? names)
    {
        if (names is not null)
        {
            Answer(names);
        }
        _gateway.DevicesReply = () =>
            Task.FromResult(new ListDevicesResponse { Devices = Both() });
        var model = NewModel();
        model.Apply(SampleHubs.Three());
        model.SetActive(true);
        return model;
    }

    private static PeerDetailViewModel Open(LanViewModel model, string name, int index = 0) =>
        model.OpenDetail(model.Peers.Rows.Where(row => row.Name == name).ElementAt(index));

    /// <summary>Each row's last line, for the rows that have one.</summary>
    private static List<string> Also(LanViewModel model) =>
        [.. model.Peers.Rows.Where(row => row.HasAlso).Select(row => $"{row.Name}: {row.Also}")];

    private static List<string> NamesOn(PeerDetailViewModel page) =>
        [.. page.PeerNames.Select(row => row.Name)];

    private static List<string> NotesOn(PeerDetailViewModel page) =>
        [.. page.PeerNames.Select(row => row.Note)];

    [TestMethod]
    public void A_row_has_the_names_set_by_hand_two_at_most()
    {
        var model = Model(NamesOf(Sample()));

        CollectionAssert.AreEqual(
            new[]
            {
                "desk-01: Also cache, docs, 6 more",
                "desk-01: Also workshop",
                "nas-04: Also bank, files",
            },
            Also(model));
        Assert.StartsWith(
            "nas-04, Also bank, files, Node, Online", model.Peers.Rows[3].AccessibleName);
    }

    [TestMethod]
    public void Search_finds_any_name_and_shows_the_match_first()
    {
        var model = Model(NamesOf(Sample()));

        model.Peers.Query = "Photos";
        CollectionAssert.AreEqual(
            new[] { "desk-01: Also photos, cache, 6 more" }, Also(model));
        model.Peers.Query = "work";
        CollectionAssert.AreEqual(
            new[] { "desk-01: Also workshop", "phone-05: Also work-phone" }, Also(model));
        model.Peers.Query = "nas";
        CollectionAssert.AreEqual(new[] { "nas-04: Also bank, files" }, Also(model));
    }

    [TestMethod]
    public void A_peers_page_has_each_name_once_with_what_it_is()
    {
        var model = Model(NamesOf(Sample()));

        var nas = Open(model, "nas-04");
        Assert.AreEqual(
            "Use them wherever you would type the address. They lead to 10.66.0.24.",
            nas.NamesIntro);
        CollectionAssert.AreEqual(new[] { "nas-04", "bank", "files" }, NamesOn(nas));
        CollectionAssert.AreEqual(
            new[] { "Its own name", "Set by hand", "Set by hand" }, NotesOn(nas));
        Assert.AreEqual("Copy bank", nas.PeerNames[1].CopyName);

        var phone = Open(model, "phone-05");
        CollectionAssert.AreEqual(new[] { "phone-05", "work-phone" }, NamesOn(phone));
        CollectionAssert.AreEqual(
            new[] { "Its name on home", "Its name on office" }, NotesOn(phone));
    }

    [TestMethod]
    public void A_short_name_that_leads_elsewhere_shows_in_full_with_the_reason()
    {
        var desk = Open(Model(NamesOf(Sample())), "desk-01", 1);

        Assert.AreEqual("Use them wherever you would type the address.", desk.NamesIntro);
        CollectionAssert.AreEqual(
            new[] { "desk-01.office.groupn.internal", "workshop" }, NamesOn(desk));
        Assert.AreEqual(
            "Its full name. The short one leads to desk-01 on home", desk.PeerNames[0].Note);
    }

    [TestMethod]
    public void A_short_name_given_to_another_peer_by_hand_says_another_device()
    {
        var build = Open(
            Model(NamesOf(
            [
                AtHome("nas-04", 24, "build-01"), AtOffice("build-01", 15, isShort: false),
            ])),
            "build-01");

        CollectionAssert.AreEqual(
            new[] { "Its full name. The short one leads to another device on home" },
            NotesOn(build));
    }

    [TestMethod]
    public void Full_names_only_show_and_copy_with_the_ending()
    {
        var model = Model(NamesOf(Sample(), NameSupport.FullOnly));

        CollectionAssert.AreEqual(
            new[] { "nas-04.groupn.internal", "bank.groupn.internal", "files.groupn.internal" },
            NamesOn(Open(model, "nas-04")));
        Assert.AreEqual("laptop-07.groupn.internal", model.OwnName);
        Assert.AreEqual(
            "build-01.groupn.internal · Online", model.TrayPeers.PeerNames?[0].Label);
    }

    [TestMethod]
    public void Where_no_name_works_none_shows()
    {
        var model = Model(NamesOf(Sample(), NameSupport.Unsupported));

        Assert.IsFalse(Open(model, "nas-04").HasNames);
        Assert.IsEmpty(Also(model));
        Assert.IsNull(model.TrayPeers.PeerNames);
        Assert.IsNull(model.OwnName);
        Assert.IsTrue(model.KnowsNames);
    }

    [TestMethod]
    public async Task An_older_agent_has_no_names_and_a_failed_read_keeps_them()
    {
        var model = Model(null);
        Assert.IsFalse(model.KnowsNames);
        Assert.IsNull(model.TrayPeers.PeerNames);
        Assert.IsFalse(Open(model, "nas-04").HasNames);

        Answer(NamesOf(Sample()));
        await model.RefreshCommand.ExecuteAsync(null);
        Assert.HasCount(3, Also(model));

        _gateway.NamesReply = () => Task.FromException<ListPeerNamesResponse>(
            new AgentUnavailableException("gone", null));
        await model.RefreshCommand.ExecuteAsync(null);
        Assert.HasCount(3, Also(model));

        model.SetUnreachable();
        Assert.IsFalse(model.KnowsNames);
    }

    [TestMethod]
    public void A_name_that_does_not_answer_now_is_left_out()
    {
        var entries = Sample();
        foreach (var entry in entries)
        {
            entry.Active = entry.Hub == SampleHubs.Office;
        }
        var model = Model(NamesOf(entries));

        CollectionAssert.AreEqual(
            new[] { "nas-04" }, NamesOn(Open(model, "nas-04")), "bank is home's");
        Assert.IsNull(model.OwnName, "home is the selected hub");
    }

    [TestMethod]
    public async Task The_menu_copies_the_first_name_of_each_device()
    {
        var model = Model(NamesOf(Sample()));

        CollectionAssert.AreEqual(
            new[]
            {
                "build-01 · Online",
                "desk-01 · Online",
                "desk-01.office.groupn.internal · Online",
                "nas-04 · Online",
                "phone-05 · Online",
            },
            model.TrayPeers.PeerNames?.Select(name => name.Label).ToList());
        Assert.AreEqual("desk-01.office.groupn.internal", model.TrayPeers.PeerNames?[2].Name);
        Assert.AreEqual("laptop-07", model.OwnName);

        _ = model.CopyNameCommand.ExecuteAsync("bank");
        await Wait.Until(() => model.Notice == "Name copied");
        Assert.AreEqual("bank", _clipboard.Text);
    }

    [TestMethod]
    public async Task The_menu_lists_ten_names_at_most()
    {
        var hosts = Enumerable.Range(1, 14).ToList();
        var model = Model(NamesOf(hosts.Select(host => AtHome($"node-{host}", 100 + host))));
        _gateway.DevicesReply = () => Task.FromResult(new ListDevicesResponse
        {
            Devices = ListOf(
                [.. hosts.Select(host =>
                    Listed(Place(SampleHubs.Home, $"node-{host}", 100 + host)))]),
        });

        await model.RefreshCommand.ExecuteAsync(null);

        Assert.HasCount(10, model.TrayPeers.PeerNames!);
    }

    [TestMethod]
    public void Names_are_asked_for_when_the_hubs_change_with_no_page_shown()
    {
        Answer(NamesOf(Sample()));
        var model = NewModel();
        model.Apply(SampleHubs.Three());
        Assert.AreEqual("laptop-07", model.OwnName);
        var reads = _gateway.NameReads;

        model.Apply(SampleHubs.Three());
        Assert.AreEqual(reads, _gateway.NameReads, "the same status asks for nothing");
        var renamed = SampleHubs.Three();
        renamed.Profiles[1].Name = "work";
        model.Apply(renamed);

        Assert.AreEqual(reads + 1, _gateway.NameReads);
        Assert.AreEqual(0, _gateway.DeviceReads);
    }
}

/// <summary>The Names dialog of a peer in Admin.</summary>
[TestClass]
public sealed class PeerNamesFormTests
{
    private readonly FakeGateway _gateway = new();

    /// <summary>
    /// The hub's peers with the names an admin gave them, by peer; null from an older hub.
    /// </summary>
    private void Answer(Dictionary<string, string[]>? given)
    {
        var list = SampleLan.Peers();
        foreach (var status in list.Peers)
        {
            status.ManualNames.Add(given?.GetValueOrDefault(status.Peer.Name) ?? []);
        }
        list.TakesManualNames = given is not null;
        _gateway.PeersReply = () => Task.FromResult(new ListPeersResponse { Peers = list });
    }

    private static Dictionary<string, string[]> Given() =>
        new() { ["nas-04"] = ["bank", "files"], ["desk-01"] = ["photos"] };

    private async Task<AdminPeersViewModel> OpenPeers(Dictionary<string, string[]>? given)
    {
        Answer(given);
        var fixture = new AdminFixture(
            _gateway, new FakeSshAgent(), new FakeSaver(), new FakeClipboard(), new MovableTime());
        var admin = await fixture.UnlockedAdmin();
        admin.Apply(SampleHubs.Three());
        await Wait.Until(() => admin.Peers.Rows.Count == 6);
        return admin.Peers;
    }

    private static AdminPeerRow Nas(AdminPeersViewModel peers) =>
        peers.Rows.Single(row => row.Name == "nas-04");

    private static async Task<PeerNamesForm> Open(AdminPeersViewModel peers)
    {
        var form = peers.NewNamesForm(Nas(peers));
        Assert.IsNotNull(form);
        Assert.IsFalse(form.CanEdit, "the hub's list is read first");
        await peers.PrepareAsync(form);
        return form;
    }

    private static string? Add(PeerNamesForm form, string name)
    {
        form.Input = name;
        form.Add();
        return form.InputError;
    }

    private static List<string> NamesIn(PeerNamesForm form) =>
        [.. form.Rows.Select(row => row.Name)];

    private void Refuse(Error reason) =>
        _gateway.ChallengeReply = _ => new CreateAdminChallengeResponse { Error = reason };

    private static Error NameTaken(string name) =>
        Admins.Refused(new ApiError
        {
            NameTaken = new ApiError.Types.NameTaken { Name = name },
        });

    [TestMethod]
    public async Task Names_are_added_and_removed_and_signed_once_as_a_whole_list()
    {
        var peers = await OpenPeers(Given());
        var form = await Open(peers);
        (string? Focus, string Spoken) changed = default;
        form.Changed += (_, change) => changed = change;
        Assert.AreEqual("Names of nas-04", form.Title);
        Assert.AreEqual(
            "Peers on home reach nas-04 by these names too. Its own name stays.", form.Intro);
        Assert.AreEqual("2 of 8", form.Count);
        Assert.IsFalse(form.CanSave || form.CanAdd);

        Assert.IsNull(Add(form, " cloud "));
        Assert.AreEqual("", form.Input);
        Assert.AreEqual((null, "cloud added, 3 of 8"), changed);
        Assert.IsTrue(form.CanSave);
        form.Remove("cloud");
        Assert.IsNull(changed.Focus, "the last one leaves the field");
        Assert.IsFalse(form.CanSave, "as before");
        form.Remove("bank");
        Assert.AreEqual("files", changed.Focus);
        form.Input = "media";
        var signed = _gateway.Challenges.Count;

        Assert.IsTrue(await peers.SaveNamesAsync(form));
        Assert.IsFalse(form.IsSaving || form.CanSave, "the dialog closes only when not saving");
        Assert.HasCount(signed + 1, _gateway.Challenges);
        Assert.AreEqual("nas-04", _gateway.Challenges[^1].SetPeerNames.Name);
        CollectionAssert.AreEqual(
            new[] { "files", "media" }, _gateway.Challenges[^1].SetPeerNames.Names.ToList());
        Assert.AreEqual("Changed the names of nas-04", peers.Notice);
    }

    [TestMethod]
    public async Task A_name_that_cannot_be_is_refused_as_it_is_added()
    {
        var peers = await OpenPeers(Given());
        var form = await Open(peers);
        var challenges = _gateway.Challenges.Count;
        foreach (var (name, why) in new[]
        {
            ("Two words", "Use lowercase letters, digits and inner hyphens, at most 63."),
            ("wpad", "Programs look up wpad by themselves, so no peer can have this name."),
            ("bank", "nas-04 already has the name bank."),
            ("nas-04", "nas-04 already has the name nas-04."),
            ("photos", "photos is used by desk-01. Pick another name."),
            ("desk-01", "desk-01 is already a peer. Pick another name."),
        })
        {
            Assert.AreEqual(why, Add(form, name));
            Assert.IsFalse(form.CanSave);
        }
        form.Input = "photo";
        Assert.IsNull(form.InputError);

        form.Input = "photos";
        Assert.IsFalse(await peers.SaveNamesAsync(form), "checked on Save too");
        Assert.IsTrue(form.HasInputError);
        Assert.HasCount(challenges, _gateway.Challenges);
    }

    [TestMethod]
    public async Task Eight_names_leave_a_sentence_in_place_of_the_field()
    {
        var form = await Open(await OpenPeers(Given()));
        foreach (var name in new[] { "a", "b", "c", "d", "e", "f" })
        {
            Assert.IsTrue(form.HasRoom);
            Assert.IsNull(Add(form, name));
        }
        Assert.IsTrue(form.IsFull);
        Assert.AreEqual(
            "A peer can have 8 more names at most. Remove one to add another.",
            PeerNamesForm.LimitText);
        Assert.IsTrue(form.CanSave);

        form.Remove("a");
        Assert.AreEqual("7 of 8", form.Count);
        Assert.IsTrue(form.HasRoom);
    }

    [TestMethod]
    public async Task A_name_taken_meanwhile_is_marked_and_the_others_can_be_saved()
    {
        var peers = await OpenPeers(Given());
        var form = await Open(peers);
        Add(form, "cloud");
        Refuse(NameTaken("cloud"));
        Answer(new() { ["nas-04"] = ["bank", "files"], ["phone-05"] = ["cloud"] });

        Assert.IsFalse(await peers.SaveNamesAsync(form));
        Assert.AreEqual(
            "cloud is used by phone-05 now. Remove it here to save the others.",
            form.Rows[2].Error);
        Assert.IsFalse(form.Rows[0].HasError);
        Assert.IsFalse(form.HasError || form.IsSaving || form.CanSave);

        form.Remove("cloud");
        form.Remove("bank");
        Assert.IsTrue(form.CanSave);
    }

    [TestMethod]
    public async Task A_save_that_fails_keeps_the_names_under_the_reason()
    {
        var peers = await OpenPeers(Given());
        var form = await Open(peers);
        Add(form, "cloud");
        Refuse(Bundles.AgentError(new AgentError
        {
            ServerUnreachable = new AgentError.Types.ServerUnreachable(),
        }));
        Assert.IsFalse(await peers.SaveNamesAsync(form));
        Assert.AreEqual(
            "The server didn't answer. Check this device's internet connection.", form.Error);
        CollectionAssert.AreEqual(new[] { "bank", "files", "cloud" }, NamesIn(form));
        Assert.IsTrue(form.CanSave);

        Refuse(Bundles.AgentError(new AgentError
        {
            AgentFailure = new AgentError.Types.AgentFailure
            {
                Detail = "home is too old for names set by hand",
            },
        }));
        Assert.IsFalse(await peers.SaveNamesAsync(form));
        Assert.AreEqual(
            "home is too old for names set by hand", form.Error, "the agent's own sentence");
    }

    [TestMethod]
    public async Task The_dialog_takes_what_the_hub_has_now()
    {
        var peers = await OpenPeers(Given());
        var form = peers.NewNamesForm(Nas(peers))!;
        Answer(new() { ["nas-04"] = ["music"] });
        await peers.PrepareAsync(form);

        CollectionAssert.AreEqual(new[] { "music" }, NamesIn(form));
        Assert.AreEqual("Remove music", form.Rows[0].RemoveName);
        form.Remove("music");
        Assert.IsTrue(form.IsEmpty);
        Assert.AreEqual("nas-04 has only its own name.", form.NoneText);
    }

    [TestMethod]
    public async Task An_older_hub_gets_the_line_in_place_of_the_dialog()
    {
        var old = await OpenPeers(null);
        Assert.AreEqual(
            "home needs a newer version to give peers more names.", old.OldHubNote);
        Assert.IsFalse(old.CanNamePeers || old.Rows[0].CanName);
        Assert.IsNull(old.NewNamesForm(old.Rows[0]));

        Answer([]);
        await old.LoadAsync();
        Assert.AreEqual("", old.OldHubNote);
        Assert.IsTrue(old.CanNamePeers && old.Rows[0].CanName);
    }

    [TestMethod]
    public async Task A_row_and_its_revoke_say_the_names_set_by_hand()
    {
        var nas = Nas(await OpenPeers(Given()));
        Assert.AreEqual("Also bank, files", nas.Also);
        Assert.AreEqual(
            "nas-04, Also bank, files, Node, 10.66.0.24 · 192.168.50.0/24", nas.AccessibleName);

        const string lost =
            "nas-04 loses access now. Its keys can't be restored; it would need a new bundle.";
        foreach (var (names, end) in new (string[], string)[]
        {
            ([], ""),
            (["a"], " Its name a becomes free."),
            (["a", "b"], " Its names a and b become free."),
            (["a", "b", "c"], " Its names a, b and c become free."),
            (["a", "b", "c", "d", "e"], " Its 5 other names become free."),
        })
        {
            Assert.AreEqual(lost + end, (nas with { PeerNames = names }).RevokeBody);
        }
    }

    [TestMethod]
    public async Task A_new_peer_under_a_name_set_by_hand_says_who_has_it()
    {
        var peers = await OpenPeers(Given());
        var form = peers.NewAddForm();
        form.Name = "bank";
        form.Host.Input = "40";
        Refuse(NameTaken("bank"));

        Assert.IsFalse(await peers.AddAsync(form));
        Assert.AreEqual("bank is used by nas-04. Pick another name.", form.NameError);
    }
}
