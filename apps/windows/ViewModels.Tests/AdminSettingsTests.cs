using GrouPN.Agent.V1;
using GrouPN.ViewModels.Admin;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class AdminSettingsTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeClipboard _clipboard = new();

    private async Task<AdminViewModel> OnSettings(CdnSettings? cdn)
    {
        _gateway.SettingsReply = () => new GetServerSettingsResponse
        {
            Settings = Admins.Settings(cdn),
        };
        var admin = await new AdminFixture(
            _gateway,
            new FakeSshAgent(),
            new FakeSaver(),
            _clipboard,
            new MovableTime()).UnlockedAdmin();
        admin.OpenSectionCommand.Execute(AdminSection.Settings);
        await Wait.Until(() => admin.Settings.IsLoaded);
        return admin;
    }

    [TestMethod]
    public async Task The_page_shows_the_servers_current_values()
    {
        var admin = await OnSettings(Admins.Cdn());
        var settings = admin.Settings;

        Assert.AreEqual(Strings.AdminSettingsTitle, admin.Title);
        Assert.AreEqual("www.example.com", settings.Sni);
        Assert.IsTrue(settings.IsCdnOn);
        Assert.AreEqual("cdn.example.com", settings.CdnSummary);
        Assert.AreEqual("Port 2053 · edge 198.51.100.7", settings.CdnDetail);
        Assert.AreEqual(Strings.AdminCdnChange, settings.CdnSetLabel);
        Assert.AreEqual(Strings.AdminSniImpactCdn, settings.SniImpact);

        var off = await OnSettings(cdn: null);
        Assert.IsFalse(off.Settings.IsCdnOn);
        Assert.AreEqual(Strings.AdminCdnOff, off.Settings.CdnSummary);
        Assert.AreEqual("", off.Settings.CdnDetail);
        Assert.AreEqual(Strings.AdminCdnTurnOn, off.Settings.CdnSetLabel);
        Assert.AreEqual(Strings.AdminSniImpactNoCdn, off.Settings.SniImpact);
    }

    [TestMethod]
    public async Task A_read_after_the_servers_unlock_window_locks_admin()
    {
        var admin = await OnSettings(cdn: null);
        _gateway.SettingsReply = () => new GetServerSettingsResponse
        {
            Error = Admins.Refused(new ApiError { AdminOnly = new ApiError.Types.AdminOnly() }),
        };

        await admin.Settings.LoadCommand.ExecuteAsync(null);

        Assert.AreEqual(Strings.AdminLockedExpired, admin.Settings.Error);
        Assert.IsFalse(admin.Session.IsUnlocked);
        Assert.AreEqual(AdminSection.Unlock, admin.Section);
    }

    [TestMethod]
    public async Task The_sni_is_checked_then_signed_and_read_again()
    {
        var admin = await OnSettings(cdn: null);
        var settings = admin.Settings;
        var form = settings.NewSniForm();
        Assert.AreEqual("Now www.example.com.", form.Now);

        form.Input = "www.example.com";
        Assert.AreEqual(Strings.AdminSniSame, form.InputError);
        form.Input = "not a domain";
        Assert.AreEqual(Strings.AdminDomainInvalid, form.InputError);
        Assert.IsFalse(form.CanSave);
        form.Input = "WWW.Example.org.";
        Assert.IsNull(form.InputError);
        Assert.AreEqual("www.example.org", form.Sni);
        var reads = _gateway.SettingsReads;

        Assert.IsTrue(await settings.ChangeSniAsync(form));

        Assert.AreEqual("www.example.org", _gateway.Challenges[^1].SetRealitySni.Sni);
        Assert.AreEqual("Changed the SNI to www.example.org", settings.Notice);
        Assert.IsFalse(settings.HasRootStep);
        Assert.AreEqual(reads + 1, _gateway.SettingsReads);
    }

    [TestMethod]
    public async Task Turning_the_cdn_on_shows_the_root_step_to_copy()
    {
        var admin = await OnSettings(cdn: null);
        var settings = admin.Settings;
        _gateway.RunReply = _ => Task.FromResult(new RunAdminActionResponse
        {
            Outcome = new AdminOutcome
            {
                SettingsChanged = new AdminOutcome.Types.SettingsChanged
                {
                    RootStep = Admins.OnStep,
                },
            },
        });
        var form = settings.NewCdnForm();
        Assert.IsTrue(form.IsNew);
        Assert.IsTrue(form.CanPickPort);
        form.Domain = "cdn.example.com";
        form.PortIndex = CdnForm.Ports.ToList().IndexOf(8443);

        Assert.IsTrue(await settings.SetCdnAsync(form));

        var sent = _gateway.Challenges[^1].SetCdn.Cdn;
        Assert.AreEqual("cdn.example.com", sent.Domain);
        Assert.AreEqual(8443u, sent.OriginPort);
        Assert.IsFalse(sent.HasEdge);
        Assert.AreEqual(Admins.OnStep, settings.RootStep);
        settings.CopyRootStepCommand.Execute(null);
        Assert.AreEqual(Admins.OnStep, _clipboard.Text);
        settings.DismissRootStepCommand.Execute(null);
        Assert.IsFalse(settings.HasRootStep);
    }

    [TestMethod]
    public async Task A_running_cdn_keeps_its_port_and_an_unchanged_form_sends_nothing()
    {
        var admin = await OnSettings(Admins.Cdn());
        var form = admin.Settings.NewCdnForm();

        Assert.IsTrue(form.IsPortLocked);
        Assert.IsFalse(form.CanPickPort);
        Assert.AreEqual("2053", form.PortNames[form.PortIndex]);
        Assert.IsFalse(form.CanSave, "nothing changed");

        form.Edge = "1.2.3";
        Assert.AreEqual(Strings.AdminEdgeInvalid, form.EdgeError);
        Assert.IsFalse(form.CanSave);
        form.Edge = "edge.example.net";
        Assert.IsNull(form.EdgeError);
        Assert.IsTrue(form.CanSave);
    }

    [TestMethod]
    public async Task Turning_the_cdn_off_sends_no_settings()
    {
        var admin = await OnSettings(Admins.Cdn());

        Assert.IsTrue(await admin.Settings.TurnOffCdnAsync());

        var sent = _gateway.Challenges[^1];
        Assert.AreEqual(AdminAction.ActionOneofCase.SetCdn, sent.ActionCase);
        Assert.IsNull(sent.SetCdn.Cdn);
        Assert.AreEqual(Strings.AdminCdnTurnedOff, admin.Settings.Notice);
    }

    [TestMethod]
    public async Task A_refused_change_shows_on_its_form()
    {
        var admin = await OnSettings(Admins.Cdn());
        _gateway.ChallengeReply = _ => new CreateAdminChallengeResponse
        {
            Error = Admins.Refused(new ApiError
            {
                Invalid = new ApiError.Types.Invalid { Message = "turn it off first" },
            }),
        };
        var form = admin.Settings.NewCdnForm();
        form.Domain = "cdn2.example.com";

        Assert.IsFalse(await admin.Settings.SetCdnAsync(form));

        StringAssert.Contains(form.Error, "turn it off first");
        Assert.IsFalse(form.IsBusy);
        Assert.IsNull(admin.Settings.Notice);
    }

    [TestMethod]
    public void Domain_names_and_edges_follow_the_agents_rules()
    {
        Assert.AreEqual("www.example.org", DomainNames.Normalize(" WWW.example.org. "));
        Assert.IsNull(DomainNames.Normalize(""));
        Assert.IsNull(DomainNames.Normalize("-bad.example.com"));
        Assert.IsNull(DomainNames.Normalize("bad..example.com"));
        Assert.IsNull(DomainNames.Normalize("under_score.example.com"));
        Assert.IsNull(DomainNames.Normalize("example.123"), "a numeric last label");
        Assert.IsNull(DomainNames.Normalize(new string('a', 64) + ".com"));
        Assert.IsNull(DomainNames.Normalize("bücher.example"), "only the xn-- form");

        Assert.AreEqual("104.16.0.1", DomainNames.NormalizeHost("104.16.0.1"));
        Assert.IsNull(DomainNames.NormalizeHost("104.16.0"));
        Assert.IsNull(DomainNames.NormalizeHost("104.016.0.1"));
        Assert.AreEqual("edge.example.net", DomainNames.NormalizeHost("edge.example.net"));
    }
}
