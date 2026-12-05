using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AdminServicesTests
{
    private readonly FakeGateway _gateway = new();
    private readonly MovableTime _clock = new();

    private Task<AdminViewModel> UnlockedAdmin() =>
        new AdminFixture(_gateway, new FakeSshAgent(), new FakeSaver(), new FakeClipboard(), _clock)
            .UnlockedAdmin();

    private async Task<AdminViewModel> OnServicesOf(string peer)
    {
        var admin = await UnlockedAdmin();
        admin.OpenSectionCommand.Execute(AdminSection.Services);
        await Wait.Until(() => admin.Services.Rows.Count == 6);
        admin.OpenPeerServices(admin.Services.Rows.Single(row => row.Name == peer));
        return admin;
    }

    [TestMethod]
    public async Task The_list_shows_every_peer_with_its_service_count()
    {
        var admin = await UnlockedAdmin();
        admin.OpenSectionCommand.Execute(AdminSection.Services);
        await Wait.Until(() => admin.Services.Rows.Count == 6);

        Assert.AreEqual(Strings.AdminServicesTitle, admin.Title);
        var nas = admin.Services.Rows.Single(row => row.Name == "nas-04");
        Assert.AreEqual("10.66.0.24 · 3 services", nas.Detail);
        Assert.AreEqual(" · Node", nas.KindSuffix);
        var phone = admin.Services.Rows.Single(row => row.Name == "phone-05");
        Assert.AreEqual("10.66.0.26 · 0 services", phone.Detail);
        CollectionAssert.AreEqual(
            new[] { "laptop-07", "desk-01", "laptop-02", "nas-04", "phone-03", "phone-05" },
            admin.Services.Rows.Select(row => row.Name).ToList(),
            "by address");
    }

    [TestMethod]
    public async Task Editing_a_service_signs_the_peers_whole_list()
    {
        var admin = await OnServicesOf("nas-04");
        var services = admin.Services;
        Assert.AreEqual(AdminSection.PeerServices, admin.Section);
        Assert.AreEqual("Admin · Services of nas-04", admin.Title);
        Assert.AreEqual(3, services.ServiceRows.Count);
        var reads = _gateway.ServiceReads;

        var photos = services.ServiceRows[1];
        var editor = services.CreateEditor(photos);
        Assert.AreEqual("Photos web app", editor.Name);
        editor.Port = "8081";
        Assert.IsTrue(await services.SaveEditorAsync(editor, photos));

        var sent = _gateway.Challenges[^1].SetPeerServices;
        Assert.AreEqual("nas-04", sent.Name);
        CollectionAssert.AreEqual(
            new uint[] { 445, 8081, 8096 },
            sent.Services.Select(service => service.Port).ToList());
        Assert.AreEqual("Changed the services of nas-04", services.Notice);
        Assert.AreEqual(reads + 1, _gateway.ServiceReads, "the lists are read again");
    }

    [TestMethod]
    public async Task Add_and_remove_send_the_list_with_and_without_the_service()
    {
        var admin = await OnServicesOf("desk-01");
        var services = admin.Services;

        var editor = services.CreateEditor(null);
        editor.Name = "Web";
        editor.Port = "22";
        Assert.IsFalse(editor.IsValid, "TCP 22 is on desk-01's list already");
        StringAssert.Contains(editor.PortError, "TCP 22");
        editor.Port = "8080";
        Assert.IsTrue(await services.SaveEditorAsync(editor, null));
        Assert.AreEqual(3, _gateway.Challenges[^1].SetPeerServices.Services.Count);

        await services.RemoveCommand.ExecuteAsync(services.ServiceRows[0]);
        var left = _gateway.Challenges[^1].SetPeerServices.Services;
        Assert.AreEqual(1, left.Count);
        Assert.AreEqual("SSH", left[0].Name);
    }

    [TestMethod]
    public async Task A_refusal_keeps_the_dialog_open_with_the_reason()
    {
        var admin = await OnServicesOf("nas-04");
        var services = admin.Services;
        _gateway.ChallengeReply = _ => new CreateAdminChallengeResponse
        {
            Error = Admins.Refused(new ApiError
            {
                PeerNotFound = new ApiError.Types.PeerNotFound { Name = "nas-04" },
            }),
        };
        var editor = services.CreateEditor(services.ServiceRows[0]);
        editor.Name = "Files";

        Assert.IsFalse(await services.SaveEditorAsync(editor, services.ServiceRows[0]));
        Assert.AreEqual("nas-04 is no longer on the server's peers list.", editor.SaveError);
        Assert.IsFalse(editor.IsSaving);
        Assert.IsNull(services.Notice);
    }

    [TestMethod]
    public async Task A_nodes_list_says_its_own_app_may_replace_it()
    {
        var admin = await OnServicesOf("desk-01");
        Assert.IsTrue(admin.Services.HasNodeNote);
        StringAssert.Contains(admin.Services.NodeNote, "If desk-01 runs GrouPN");

        Assert.IsTrue(admin.Back());
        Assert.AreEqual(AdminSection.Services, admin.Section);
        admin.OpenPeerServices(admin.Services.Rows.Single(row => row.Name == "phone-05"));
        Assert.IsFalse(admin.Services.HasNodeNote, "a phone runs no app that announces");
        Assert.IsTrue(admin.Services.IsEmpty);
        Assert.AreEqual("phone-05 announces no services.", admin.Services.EmptyText);

        Assert.IsTrue(admin.Back());
        Assert.IsTrue(admin.Back());
        Assert.AreEqual(AdminSection.Hub, admin.Section);
    }

    [TestMethod]
    public async Task A_change_after_the_unlock_expired_sends_nothing()
    {
        var admin = await OnServicesOf("nas-04");
        var asked = _gateway.Challenges.Count;
        _clock.Now += AdminSession.UnlockLifetime;
        var editor = admin.Services.CreateEditor(admin.Services.ServiceRows[0]);
        editor.Name = "Files";

        Assert.IsFalse(await admin.Services.SaveEditorAsync(editor, admin.Services.ServiceRows[0]));
        Assert.AreEqual(asked, _gateway.Challenges.Count);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
    }
}
