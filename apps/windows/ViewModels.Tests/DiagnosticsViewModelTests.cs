using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Diagnostics;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class DiagnosticsViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly FakeSaver _saver = new();

    private DiagnosticsViewModel Model(AgentStatus status)
    {
        var model = new DiagnosticsViewModel(
            _gateway,
            _saver,
            new FixedTime(),
            CultureInfo.InvariantCulture);
        model.Apply(status);
        return model;
    }

    private static List<string> Lines(DiagnosticsViewModel model) =>
        model.Rows.Select(row => $"{row.Label}: {row.Value}").ToList();

    [TestMethod]
    public void A_healthy_tunnel_lists_every_row_in_the_designs_order()
    {
        var model = Model(Statuses.With(Statuses.Connected(), Statuses.Health()));

        CollectionAssert.AreEqual(
            new[]
            {
                "Connection: Connected since 09:14",
                "Profile and exit route: Full · REALITY",
                "WireGuard interface: Up, MTU 60000",
                "Latest handshake: 12 s ago",
                "Stream: Sending and receiving",
                "wgframe port: 127.0.0.1:51821 listening",
                "Exit route: REALITY, last success 12 s ago",
                "Router TUN: Up",
                "wgframe: Running, 0 restarts in 24 h",
                "Transfer: 1.2 GB received, 384 MB sent",
                "Health checked: 09:30:05",
            },
            Lines(model));
        Assert.IsFalse(model.HasLegacyWarning);
    }

    [TestMethod]
    public void Off_without_a_check_says_so()
    {
        var model = Model(Statuses.Off());

        CollectionAssert.AreEqual(
            new[]
            {
                "Connection: Off",
                "Profile and exit route: Full · REALITY",
                "Health: No check yet. The service checks while the VPN or always rules run.",
            },
            Lines(model));
    }

    [TestMethod]
    public void A_crash_loop_and_a_stale_stream_are_named_in_technical_terms()
    {
        var looping = Model(Statuses.CrashLoop());
        CollectionAssert.Contains(Lines(looping), "wgframe: Crash loop, 7 restarts in 24 h");

        var stale = Model(Statuses.StaleStream(sendOnlyFor: 40, ReconnectCause.Stream));
        var lines = Lines(stale);
        Assert.AreEqual(
            "Connection: Reconnecting since 09:14, replacing the stream (no reply)",
            lines[0]);
        CollectionAssert.Contains(lines, "Stream: Send-only since 09:29");
    }

    [TestMethod]
    public void Each_reconnect_cause_has_its_words_and_an_older_agent_names_none()
    {
        var causes = new Dictionary<ReconnectCause, string>
        {
            [ReconnectCause.Exit] = "replacing the exit connection",
            [ReconnectCause.Tunnel] = "bringing the tunnel back",
            [ReconnectCause.Network] = "after a network change or wake",
        };
        foreach (var (cause, words) in causes)
        {
            var status = Statuses.Reconnecting();
            status.Connection.Reconnecting.Cause = cause;
            Assert.AreEqual($"Reconnecting since 09:14, {words}", Model(status).Rows[0].Value);
        }

        Assert.AreEqual("Reconnecting since 09:14", Model(Statuses.Reconnecting()).Rows[0].Value);
    }

    [TestMethod]
    public void A_failing_exit_route_and_a_held_port_read_as_the_agent_reports_them()
    {
        var health = Statuses.Health();
        health.Exit = new ExitHealth
        {
            Exit = Exit.Cdn,
            Failures = 3,
            LastFailure = ExitFailure.Timeout,
        };
        health.FramePort = new PortHealth
        {
            InUse = new PortHealth.Types.InUse { By = "sing-box.exe" },
        };
        health.Tunnel.LatestHandshake = null;
        health.Tunnel.ClearMtu();
        health.ClearRouterTunUp();
        health.Processes.Add(new ProcessEntry
        {
            Name = "transport",
            Health = new ProcessHealth { Stopped = new ProcessHealth.Types.Stopped() },
        });

        var lines = Lines(Model(Statuses.With(Statuses.Down(), health)));

        Assert.AreEqual("Connection: Down since 09:14", lines[0]);
        CollectionAssert.Contains(lines, "WireGuard interface: Up");
        CollectionAssert.Contains(lines, "Latest handshake: None yet");
        CollectionAssert.Contains(lines, "wgframe port: 127.0.0.1:51821 held by sing-box.exe");
        CollectionAssert.Contains(
            lines,
            "Exit route: CDN fallback, no success yet, 3 failures in a row, "
                + "last failure: timed out");
        CollectionAssert.Contains(lines, "transport: Stopped");
        Assert.IsFalse(lines.Any(line => line.StartsWith("Router TUN", StringComparison.Ordinal)));
    }

    [TestMethod]
    public void Sizes_use_binary_units_with_one_decimal_under_a_hundred()
    {
        var text = new DiagnosticsText(new FixedTime(), CultureInfo.InvariantCulture);

        Assert.AreEqual("512 bytes", text.Size(512));
        Assert.AreEqual("1.5 KB", text.Size(1536));
        Assert.AreEqual("384 MB", text.Size(402_653_184));
        Assert.AreEqual("1.2 GB", text.Size(1_288_490_188));
        Assert.AreEqual("2048 GB", text.Size(2_199_023_255_552));
    }

    [TestMethod]
    public void Legacy_services_bring_the_warning()
    {
        var health = Statuses.Health();
        health.LegacyServices.Add("StealthSingBox");
        health.LegacyServices.Add("wgframe");

        var model = Model(Statuses.With(Statuses.Connected(), health));

        Assert.IsTrue(model.HasLegacyWarning);
        Assert.AreEqual(
            "Old stealth-lan services found: StealthSingBox, wgframe. "
                + "They can hold the ports GrouPN needs. Stop them before connecting.",
            model.LegacyWarning);
    }

    [TestMethod]
    public async Task Export_names_this_app_and_saves_the_report_as_is()
    {
        var model = Model(Statuses.Connected());

        await model.ExportCommand.ExecuteAsync(null);

        CollectionAssert.AreEqual(
            new[] { "GrouPN for Windows 0.1.0" },
            _gateway.DiagnosticsClients);
        var file = _saver.Saves.Single().Single();
        Assert.AreEqual("GrouPN-diagnostics-20261128-0930.txt", file.Name);
        Assert.AreEqual(
            "GrouPN diagnostics\nApp         GrouPN for Windows 0.1.0\n",
            file.Content.ToStringUtf8());
        Assert.AreEqual("Diagnostics saved.", model.Notice);
        Assert.IsNull(model.Error);
        Assert.IsFalse(model.IsBusy);
    }

    [TestMethod]
    public async Task A_cancelled_save_says_nothing_and_a_failed_one_says_why()
    {
        var model = Model(Statuses.Connected());

        _saver.Result = SaveResult.Cancelled;
        await model.ExportCommand.ExecuteAsync(null);
        Assert.IsNull(model.Notice);
        Assert.IsNull(model.Error);

        _saver.Result = SaveResult.Failed;
        await model.ExportCommand.ExecuteAsync(null);
        Assert.AreEqual(
            "The diagnostics file couldn't be saved. Pick another place.",
            model.Error);
        Assert.IsNull(model.Notice);
    }

    [TestMethod]
    public async Task A_refused_or_failed_export_goes_to_the_error_line_and_saves_nothing()
    {
        var model = Model(Statuses.Connected());

        _gateway.DiagnosticsReply = () => new ExportDiagnosticsResponse
        {
            Error = Bundles.AgentError(new AgentError { Busy = new AgentError.Types.Busy() }),
        };
        await model.ExportCommand.ExecuteAsync(null);
        Assert.AreEqual("GrouPN is busy with another change. Try again in a moment.", model.Error);

        _gateway.DiagnosticsUnavailable = true;
        await model.ExportCommand.ExecuteAsync(null);
        Assert.AreEqual("Can't reach the GrouPN service.", model.Error);
        Assert.IsEmpty(_saver.Saves);
        Assert.IsFalse(model.IsBusy);
    }

    [TestMethod]
    public async Task Opening_the_page_clears_the_last_exports_line()
    {
        var model = Model(Statuses.Connected());
        await model.ExportCommand.ExecuteAsync(null);
        Assert.IsTrue(model.HasNotice);

        model.Open();

        Assert.IsFalse(model.HasNotice);
        Assert.IsFalse(model.HasError);
    }
}
