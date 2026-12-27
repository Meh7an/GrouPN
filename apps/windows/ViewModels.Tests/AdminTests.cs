using System.Net;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AdminTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeSshAgent _agent = new();
    private readonly FakeSaver _saver = new();
    private readonly MovableTime _clock = new();

    private AdminFixture Fixture => new(_gateway, _agent, _saver, new FakeClipboard(), _clock);

    private AdminViewModel NewAdmin() => Fixture.NewAdmin();

    private static AgentStatus ConnectedIn(Profile profile)
    {
        var status = Statuses.Connected();
        status.Connection.Connected.Selection = new Selection
        {
            Profile = profile,
            Exit = Exit.Reality,
        };
        status.Selection = status.Connection.Connected.Selection;
        return status;
    }

    private Task<AdminViewModel> UnlockedAdmin() => Fixture.UnlockedAdmin();

    [TestMethod]
    public void Admin_needs_the_vpn_up_in_lan_or_full()
    {
        var admin = NewAdmin();
        admin.Apply(Statuses.Off());
        admin.Open();
        Assert.AreEqual(AdminSection.Unavailable, admin.Section);
        Assert.AreEqual(Strings.AdminNeedsConnection, admin.UnavailableBody);

        admin.Apply(ConnectedIn(Profile.Internet));
        Assert.AreEqual(AdminSection.Unavailable, admin.Section);
        Assert.AreEqual(Strings.AdminNeedsLan, admin.UnavailableBody);
        Assert.AreEqual(0, _gateway.Challenges.Count);
    }

    [TestMethod]
    public async Task Opening_lists_the_agents_keys_and_picks_the_first()
    {
        var admin = NewAdmin();
        admin.Apply(Statuses.Connected());
        admin.Open();

        await Wait.Until(() => admin.Keys.Count == 2);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
        Assert.AreEqual(FakeSshAgent.Ed25519, admin.SelectedKey?.Key);
        Assert.AreEqual("you@laptop-07 · ed25519", admin.Keys[0].Title);
        Assert.AreEqual("Security key · sk-ed25519", admin.Keys[1].Title);
        StringAssert.Contains(admin.Keys[1].Detail, "Touch the key");
    }

    [TestMethod]
    public async Task No_agent_shows_how_to_start_one()
    {
        _agent.Unavailable = true;
        var admin = NewAdmin();
        admin.Apply(Statuses.Connected());
        admin.Open();

        await Wait.Until(() => !admin.IsLoadingKeys);
        Assert.IsTrue(admin.HasNoKeys);
        Assert.AreEqual(Strings.AdminNoAgent, admin.NoKeysText);
        Assert.IsFalse(admin.UnlockCommand.CanExecute(null));
    }

    [TestMethod]
    public async Task Unlock_signs_the_servers_text_and_opens_the_hub()
    {
        var admin = await UnlockedAdmin();

        Assert.AreEqual(AdminAction.ActionOneofCase.Unlock, _gateway.Challenges[0].ActionCase);
        var expected = SshSignature.SignedData(
            SshSignature.AdminNamespace,
            "GrouPN admin challenge v1\nnonce: " + _gateway.Runs[0].Nonce + "\n");
        CollectionAssert.AreEqual(expected, _agent.Signed[0]);
        StringAssert.StartsWith(_gateway.Runs[0].Signature, "-----BEGIN SSH SIGNATURE-----\n");
        Assert.IsTrue(admin.Session.IsUnlocked);
        StringAssert.Contains(admin.UnlockedAs, "you@laptop-07");
        await Wait.Until(() => admin.Peers.Rows.Count == 6);
    }

    [TestMethod]
    public async Task A_key_off_the_admin_list_stays_locked_with_the_reason()
    {
        _gateway.RunReply = _ => Task.FromResult(
            new RunAdminActionResponse { Error = Admins.KeyNotAdmin() });
        var admin = NewAdmin();
        admin.Apply(Statuses.Connected());
        admin.Open();
        await Wait.Until(() => admin.SelectedKey is not null);

        await admin.UnlockCommand.ExecuteAsync(null);

        Assert.AreEqual(AdminSection.Unlock, admin.Section);
        Assert.IsFalse(admin.Session.IsUnlocked);
        Assert.AreEqual(Strings.ErrorKeyNotAdmin, admin.UnlockError);
    }

    [TestMethod]
    public async Task A_signature_the_agent_refuses_sends_nothing()
    {
        _agent.Refuses = true;
        var admin = NewAdmin();
        admin.Apply(Statuses.Connected());
        admin.Open();
        await Wait.Until(() => admin.SelectedKey is not null);

        await admin.UnlockCommand.ExecuteAsync(null);

        Assert.AreEqual(Strings.AdminNotSigned, admin.UnlockError);
        Assert.AreEqual(0, _gateway.Runs.Count);
    }

    [TestMethod]
    public async Task Admin_locks_after_15_minutes_and_when_the_vpn_leaves_lan()
    {
        var admin = await UnlockedAdmin();
        _clock.Now += AdminSession.UnlockLifetime;

        var result = await admin.Session.RunAsync(new AdminAction
        {
            RevokePeer = new AdminAction.Types.RevokePeer { Name = "laptop-02" },
        });

        Assert.IsFalse(result.Succeeded);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
        Assert.AreEqual(Strings.AdminLockedExpired, admin.UnlockError);
        Assert.AreEqual(1, _gateway.Challenges.Count, "only the Unlock was asked for");

        var again = await UnlockedAdmin();
        again.Apply(ConnectedIn(Profile.Internet));
        Assert.AreEqual(AdminSection.Unavailable, again.Section);
        _clock.Now += AdminSession.ReconnectGrace + TimeSpan.FromSeconds(1);
        again.Apply(Statuses.Connected());
        await Wait.Until(() => again.Section == AdminSection.Unlock);
        Assert.IsFalse(again.Session.IsUnlocked);
        Assert.AreEqual(Strings.AdminLockedDisconnected, again.UnlockError);
    }

    [TestMethod]
    public async Task Admin_stays_unlocked_when_the_vpn_is_back_within_the_grace()
    {
        var admin = await UnlockedAdmin();
        admin.Apply(ConnectedIn(Profile.Internet));
        Assert.AreEqual(AdminSection.Unavailable, admin.Section);
        _clock.Now += AdminSession.ReconnectGrace;

        admin.Apply(Statuses.Connected());

        await Wait.Until(() => admin.Section == AdminSection.Hub);
        Assert.IsTrue(admin.Session.IsUnlocked);
        Assert.IsNull(admin.UnlockError);
    }

    [TestMethod]
    public async Task Adding_a_peer_signs_it_and_offers_its_bundle()
    {
        var admin = await UnlockedAdmin();
        var peers = admin.Peers;
        var form = peers.NewAddForm();
        Assert.IsNull(await peers.LoadFreeAsync(form.Host, fillLowest: true));
        Assert.AreEqual("2", form.Host.Input);
        form.Name = "test-01";
        form.Host.Input = "30";
        form.Subnets = "192.168.60.0/24";

        Assert.IsTrue(await peers.AddAsync(form));

        var added = _gateway.Challenges[^1].AddPeer.Peer;
        Assert.AreEqual("test-01", added.Name);
        Assert.AreEqual(DeviceKind.Node, added.Kind);
        Assert.AreEqual(30u, added.Host.Number);
        CollectionAssert.AreEqual(new[] { "192.168.60.0/24" }, added.Subnets.ToList());
        Assert.AreEqual("test-01", peers.Added);

        await peers.SaveBundleCommand.ExecuteAsync("test-01");
        Assert.AreEqual("test-01.groupn", _saver.Saves[0][0].Name);
        Assert.IsNull(peers.Added);
        Assert.AreEqual("Saved the bundle for test-01", peers.Notice);
    }

    [TestMethod]
    public async Task A_taken_name_or_address_shows_on_its_field()
    {
        var admin = await UnlockedAdmin();
        var peers = admin.Peers;
        var form = peers.NewAddForm();
        form.Name = "desk-01";
        form.Host.Input = "40";
        _gateway.ChallengeReply = _ => new CreateAdminChallengeResponse
        {
            Error = Admins.Refused(new ApiError
            {
                NameTaken = new ApiError.Types.NameTaken { Name = "desk-01" },
            }),
        };

        Assert.IsFalse(await peers.AddAsync(form));
        Assert.AreEqual("desk-01 is already a peer. Pick another name.", form.NameError);

        form.Name = "test-01";
        form.Host.Input = "22";
        _gateway.ChallengeReply = _ => new CreateAdminChallengeResponse
        {
            Error = Device.Taken(22, "desk-01"),
        };
        Assert.IsFalse(await peers.AddAsync(form));
        StringAssert.Contains(form.Host.Error, "desk-01");
        Assert.IsFalse(form.HasError);
    }

    [TestMethod]
    public async Task Revoke_and_move_are_signed_and_read_the_list_again()
    {
        var admin = await UnlockedAdmin();
        var peers = admin.Peers;
        await Wait.Until(() => peers.Rows.Count == 6);
        var laptop = peers.Rows.Single(row => row.Name == "laptop-02");
        var reads = _gateway.PeerReads;

        await peers.RevokeAsync(laptop);
        Assert.AreEqual("laptop-02", _gateway.Challenges[^1].RevokePeer.Name);
        Assert.AreEqual("Revoked laptop-02", peers.Notice);
        Assert.AreEqual(reads + 1, _gateway.PeerReads);

        var nas = peers.Rows.Single(row => row.Name == "nas-04");
        var field = peers.NewMoveField(nas);
        field.Input = "24";
        Assert.AreEqual(Strings.AdminMoveSameAddress, field.Error);
        field.Input = "31";
        Assert.IsTrue(await peers.MoveAsync(nas, field));
        Assert.AreEqual(31u, _gateway.Challenges[^1].ReaddressPeer.Host.Number);
        Assert.AreEqual("Moved nas-04 to 10.66.0.31", peers.Notice);
    }

    [TestMethod]
    public async Task A_groupn_phones_code_is_shown_and_never_saved()
    {
        var admin = await UnlockedAdmin();
        _gateway.RunReply = action =>
        {
            var outcome = Admins.Outcome(action);
            outcome.BundleExported.Qr = new QrCode
            {
                Size = 2,
                Modules = Google.Protobuf.ByteString.CopyFrom(1, 0, 0, 1),
            };
            return Task.FromResult(new RunAdminActionResponse { Outcome = outcome });
        };

        var code = await admin.Peers.ShowCodeAsync("phone-06");

        Assert.IsNotNull(code);
        Assert.AreEqual("Scan this code on phone-06", code.Title);
        Assert.IsTrue(code.IsDark(1, 1));
        Assert.IsFalse(code.IsDark(0, 1));
        Assert.AreEqual(0, _saver.Saves.Count);
        Assert.AreEqual("phone-06", _gateway.Challenges[^1].ExportBundle.Name);

        _gateway.RunReply = action =>
            Task.FromResult(new RunAdminActionResponse { Outcome = Admins.Outcome(action) });
        Assert.IsNull(await admin.Peers.ShowCodeAsync("desk-01"));
        Assert.IsTrue(admin.Peers.HasError);
    }

    [TestMethod]
    public async Task A_bundle_is_never_saved_over_a_file()
    {
        var admin = await UnlockedAdmin();
        _saver.Result = SaveResult.Exists;

        await admin.Peers.SaveBundleCommand.ExecuteAsync("desk-01");

        Assert.AreEqual(Strings.AdminBundleExists, admin.Peers.Notice);
        Assert.AreEqual("desk-01", _gateway.Challenges[^1].ExportBundle.Name);
    }

    [TestMethod]
    public async Task The_audit_log_locks_admin_when_the_server_says_admin_is_needed()
    {
        var admin = await UnlockedAdmin();
        _gateway.AuditReply = () => new GetAuditLogResponse
        {
            Error = Admins.Refused(new ApiError { AdminOnly = new ApiError.Types.AdminOnly() }),
        };

        await admin.Audit.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual(Strings.AdminLockedExpired, admin.Audit.Error);
        Assert.IsFalse(admin.Session.IsUnlocked);
    }

    [TestMethod]
    public void Names_and_subnets_are_checked_before_anything_is_sent()
    {
        Assert.IsNull(AddPeerForm.CheckName("desk-02"));
        Assert.IsNotNull(AddPeerForm.CheckName("Desk-02"));
        Assert.IsNotNull(AddPeerForm.CheckName("-desk"));
        Assert.IsNotNull(AddPeerForm.CheckName(new string('a', 64)));

        var overlay = IPNetwork.Parse("10.66.0.0/24");
        string? Check(params string[] subnets) => AddPeerForm.CheckSubnets(subnets, overlay);
        Assert.IsNull(Check("192.168.50.0/24", "10.1.0.0/16"));
        Assert.IsNotNull(Check("192.168.50.1/24"), "host bits set");
        Assert.IsNotNull(Check("192.168.050.0/24"), "a leading zero");
        Assert.IsNotNull(Check("10.66.0.0/16"), "holds the overlay");
        Assert.IsNotNull(Check("10.0.0.0/8"), "holds the overlay");
        Assert.IsNotNull(Check("192.168.50.0/24", "192.168.50.0/24"));

        var phone = new AddPeerForm(overlay) { Subnets = "not a subnet", KindIndex = 1 };
        phone.Name = "phone-06";
        phone.Host.Input = "40";
        Assert.IsTrue(phone.CanAdd, "a phone's subnets are ignored");
        Assert.AreEqual(0, phone.ToPeer()!.Subnets.Count);
        Assert.AreEqual(DeviceKind.App, phone.ToPeer()!.Kind);
    }

    [TestMethod]
    public void Audit_lines_read_as_the_design_shows_them()
    {
        var zone = TimeZoneInfo.Utc;
        var signer = new AdminKeyRef { Comment = "you@laptop-07", Fingerprint = "SHA256:x" };
        var done = new AuditOutcome { Done = new Done() };
        var revoked = new AuditEntry
        {
            At = SampleLan.At(9, 12),
            Action = new AdminAction
            {
                RevokePeer = new AdminAction.Types.RevokePeer { Name = "laptop-02" },
            },
            Signer = signer,
            Outcome = done,
        };
        var row = AuditText.Row(revoked, FixedTime.Now, zone);
        Assert.AreEqual("Revoked laptop-02", row.Title);
        StringAssert.StartsWith(row.Detail, "Today ");
        StringAssert.EndsWith(row.Detail, " · signed by you@laptop-07 · done");
        Assert.IsFalse(row.IsRefused);

        var refused = new AuditEntry
        {
            At = Google.Protobuf.WellKnownTypes.Timestamp.FromDateTimeOffset(
                FixedTime.Now.AddDays(-1)),
            Action = new AdminAction { Unlock = new AdminAction.Types.Unlock() },
            Outcome = new AuditOutcome
            {
                Refused = new AuditOutcome.Types.Refused
                {
                    Reason = new ApiError { KeyNotAdmin = new ApiError.Types.KeyNotAdmin() },
                },
            },
        };
        var refusedRow = AuditText.Row(refused, FixedTime.Now, zone);
        Assert.AreEqual("Unlock refused", refusedRow.Title);
        StringAssert.StartsWith(refusedRow.Detail, "Yesterday ");
        StringAssert.EndsWith(refusedRow.Detail, " · key not on the admin list · refused");
        Assert.IsTrue(refusedRow.IsRefused);

        var moved = new AdminAction
        {
            ReaddressPeer = new AdminAction.Types.ReaddressPeer
            {
                Name = "nas-04",
                Host = Device.Host(24),
            },
        };
        Assert.AreEqual("Moved nas-04 to 10.66.0.24", AuditText.Action(moved, done: true));

        var switched = new AdminAction
        {
            SetPhoneApp = new AdminAction.Types.SetPhoneApp { Name = "phone-03", GroupnApp = true },
        };
        Assert.AreEqual("Switched phone-03 to GrouPN", AuditText.Action(switched, done: true));
        var back = new AdminAction
        {
            SetPhoneApp = new AdminAction.Types.SetPhoneApp { Name = "phone-03" },
        };
        Assert.AreEqual(
            "Switch phone-03 to the sing-box app", AuditText.Action(back, done: false));

        var named = new AdminAction
        {
            SetPeerNames = new AdminAction.Types.SetPeerNames { Name = "nas-04", Names = { "bank" } },
        };
        Assert.AreEqual("Changed the names of nas-04", AuditText.Action(named, done: true));
        Assert.AreEqual(
            "An admin change this app doesn't know", AuditText.Action(null, done: true));
    }
}
