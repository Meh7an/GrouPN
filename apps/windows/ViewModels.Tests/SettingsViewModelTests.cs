using System.Globalization;
using GrouPN.Agent.V1;
using GrouPN.ViewModels.Settings;

namespace GrouPN.ViewModels.Tests;

[TestClass]
public sealed class SettingsViewModelTests
{
    private readonly FakeGateway _gateway = new();
    private readonly ManualDelay _delay = new();

    private SettingsViewModel Model() =>
        new(_gateway, new FixedTime(), CultureInfo.InvariantCulture, _delay.Wait);

    private async Task<SettingsViewModel> Opened()
    {
        var model = Model();
        model.Open();
        await Wait.Until(() => model.IsLoaded);
        return model;
    }

    private static UpdatesText Text() => new(new FixedTime(), CultureInfo.InvariantCulture);

    [TestMethod]
    [DataRow("0.3.0", "0.3.1", "The GrouPN service is still 0.3.0. This app is 0.3.1.")]
    [DataRow("0.3.9", "0.3.10", "The GrouPN service is still 0.3.9. This app is 0.3.10.")]
    [DataRow("0.3.1", "0.3.1", "")]
    [DataRow("0.3.2", "0.3.1", "")]
    [DataRow("dev", "0.3.1", "")]
    public void An_older_service_is_named_only_while_it_is_older(
        string service,
        string app,
        string note) =>
        Assert.AreEqual(note, UpdatesText.OlderService(service, app));

    [TestMethod]
    public async Task The_page_says_that_the_service_is_older_than_the_app()
    {
        var model = await Opened();

        Assert.AreEqual(
            UpdatesText.OlderService(UpdateSamples.Installed, ProductInfo.Version),
            model.OlderService);
        Assert.IsTrue(model.HasOlderService);
    }

    [TestMethod]
    public void Each_result_has_its_own_sentence_and_look_and_never_the_agents_words()
    {
        var cases = new (UpdateResult Result, string Sentence, UpdateTone Tone)[]
        {
            (UpdateResult.UpToDate, "You have the newest release.", UpdateTone.Good),
            (
                UpdateResult.Available,
                "GrouPN 0.2.1 is out. Turn on automatic updates to install it.",
                UpdateTone.Info),
            (
                UpdateResult.Installing,
                "Installing GrouPN 0.2.1. Your connection stays up.",
                UpdateTone.Progress),
            (
                UpdateResult.Installed,
                "GrouPN 0.2.1 was installed 12 min ago.",
                UpdateTone.Good),
            (
                UpdateResult.RolledBack,
                "GrouPN 0.2.1 couldn't reach your hub, so 0.2.0 came back. "
                    + "This device skips 0.2.1.",
                UpdateTone.Warning),
            (
                UpdateResult.Failed,
                "Couldn't check or install the update. GrouPN tries again later.",
                UpdateTone.Info),
            (
                UpdateResult.Refused,
                "The newest release isn't signed by GrouPN, so nothing was installed.",
                UpdateTone.Refused),
            (
                UpdateResult.NoBuild,
                "This copy of GrouPN wasn't installed from a release package, "
                    + "so it doesn't update itself.",
                UpdateTone.Info),
        };
        foreach (var (result, sentence, tone) in cases)
        {
            var line = Text().Result(UpdateSamples.Checked(result, "0.2.1"));

            Assert.AreEqual(sentence, line.Text, result.ToString());
            Assert.AreEqual(tone, line.Tone, result.ToString());
        }
    }

    [TestMethod]
    public void An_install_that_ended_after_the_check_is_told_and_any_other_is_not()
    {
        var updates = UpdateSamples.Checked(UpdateResult.UpToDate);

        updates.LastInstall = UpdateSamples.Outcome(UpdateResult.RolledBack, 5, "0.2.1");
        Assert.AreEqual(UpdateTone.Warning, Text().Result(updates).Tone);

        updates.LastInstall = UpdateSamples.Outcome(UpdateResult.RolledBack, 20, "0.2.1");
        Assert.AreEqual("You have the newest release.", Text().Result(updates).Text);

        updates.LastInstall = UpdateSamples.Outcome(UpdateResult.Installing, 5, "0.2.1");
        Assert.AreEqual("You have the newest release.", Text().Result(updates).Text);

        updates.LastCheck = null;
        updates.LastInstall = UpdateSamples.Outcome(UpdateResult.Installed, 5, "0.2.1");
        Assert.AreEqual("GrouPN 0.2.1 was installed 5 min ago.", Text().Result(updates).Text);
    }

    [TestMethod]
    public async Task Before_a_first_check_it_says_never_and_shows_no_result()
    {
        var model = await Opened();

        Assert.AreEqual("GrouPN 0.2.0", model.Installed);
        Assert.AreEqual("Never", model.LastChecked);
        Assert.IsFalse(model.HasResult);
        Assert.AreEqual(UpdateTone.None, model.ResultTone);
        Assert.IsTrue(model.AutoUpdate);
        Assert.IsTrue(model.ShowsUpdates);
        Assert.AreEqual($"GrouPN {ProductInfo.Version} · service 0.2.0", model.About);
    }

    [TestMethod]
    public async Task Opening_reads_now_and_every_30_seconds_until_the_page_closes()
    {
        _gateway.AgentUpdates = UpdateSamples.Checked(UpdateResult.UpToDate);
        var announced = new List<string>();
        var model = Model();
        model.Announced += (_, text) => announced.Add(text);

        model.Open();
        await Wait.Until(() => model.IsLoaded);
        Assert.AreEqual("12 min ago", model.LastChecked);
        Assert.AreEqual("You have the newest release.", model.Result);
        Assert.IsEmpty(announced);
        Assert.AreEqual(1, _gateway.UpdateReads);

        await Wait.Until(() => _delay.PendingDurations.Contains(SettingsViewModel.RefreshInterval));
        _delay.Release(SettingsViewModel.RefreshInterval);
        await Wait.Until(() => _gateway.UpdateReads == 2);
        await Wait.Until(() => _delay.PendingDurations.Contains(SettingsViewModel.RefreshInterval));

        model.Close();
        Assert.AreEqual(0, _delay.Pending);
        Assert.IsEmpty(announced);
    }

    [TestMethod]
    public async Task The_switch_sets_automatic_updates_then_reads_again()
    {
        var model = await Opened();

        await model.SetAutoUpdateAsync(false);

        CollectionAssert.AreEqual(new[] { false }, _gateway.AutoUpdatesSet);
        Assert.AreEqual(2, _gateway.UpdateReads);
        Assert.IsFalse(model.AutoUpdate);
        Assert.IsFalse(_gateway.AgentUpdates.Enabled);
        Assert.IsFalse(model.IsSaving);
    }

    [TestMethod]
    public async Task A_refused_switch_goes_back_and_says_why()
    {
        var model = await Opened();
        _gateway.UpdateRefusal = Bundles.AgentError(new AgentError
        {
            Busy = new AgentError.Types.Busy(),
        });

        await model.SetAutoUpdateAsync(false);

        Assert.IsTrue(model.AutoUpdate);
        Assert.AreEqual("GrouPN is busy with another change. Try again in a moment.", model.Error);
        Assert.AreEqual(1, _gateway.UpdateReads);
    }

    [TestMethod]
    public async Task An_agent_before_revision_10_says_a_newer_service_is_needed()
    {
        _gateway.UpdatesOutdated = true;

        var model = await Opened();

        Assert.IsTrue(model.NeedsNewerService);
        Assert.IsFalse(model.ShowsUpdates);
        Assert.IsFalse(model.CanToggle);
        Assert.IsFalse(model.CheckNowCommand.CanExecute(null));
        Assert.IsNull(model.Error);
        Assert.AreEqual(
            "Automatic updates need a newer GrouPN service.",
            ProductText.UpdatesNeedNewerService);
        await Wait.Until(
            () => model.About == $"GrouPN {ProductInfo.Version} · service 0.1.2");
    }

    [TestMethod]
    public async Task An_unreachable_agent_goes_to_the_error_line_until_a_read_works()
    {
        _gateway.UpdatesUnavailable = true;
        var model = Model();
        model.Open();
        await Wait.Until(() => model.HasError);
        Assert.AreEqual("Can't reach the GrouPN service.", model.Error);
        Assert.IsFalse(model.NeedsNewerService);
        Assert.IsFalse(model.ShowsUpdates);

        _gateway.UpdatesUnavailable = false;
        await model.RefreshCommand.ExecuteAsync(null);

        Assert.IsNull(model.Error);
        Assert.IsTrue(model.ShowsUpdates);
    }

    [TestMethod]
    public async Task Check_now_asks_the_agent_and_reads_until_the_result_changes()
    {
        var model = await Opened();
        var announced = new List<string>();
        model.Announced += (_, text) => announced.Add(text);

        await model.CheckNowCommand.ExecuteAsync(null);

        Assert.AreEqual(1, _gateway.UpdateChecks);
        await Wait.Until(() => _delay.PendingDurations.Contains(SettingsViewModel.CheckReads[0]));
        _delay.Release(SettingsViewModel.CheckReads[0]);
        await Wait.Until(() => announced.Count == 1);
        Assert.AreEqual("You have the newest release.", announced[0]);
        Assert.AreEqual("0 s ago", model.LastChecked);
        Assert.AreEqual(2, _gateway.UpdateReads);
        Assert.IsFalse(_delay.PendingDurations.Contains(SettingsViewModel.CheckReads[1]));
    }

    [TestMethod]
    public async Task Check_now_keeps_reading_while_nothing_changes_and_is_off_while_installing()
    {
        _gateway.AgentUpdates = UpdateSamples.Checked(UpdateResult.UpToDate);
        var model = await Opened();
        var announced = new List<string>();
        model.Announced += (_, text) => announced.Add(text);

        await model.CheckNowCommand.ExecuteAsync(null);
        // The agent's check is still running: the first read after it finds the old result.
        _gateway.AgentUpdates = UpdateSamples.Checked(UpdateResult.UpToDate);
        await Wait.Until(() => _delay.PendingDurations.Contains(SettingsViewModel.CheckReads[0]));
        _delay.Release(SettingsViewModel.CheckReads[0]);
        await Wait.Until(() => _delay.PendingDurations.Contains(SettingsViewModel.CheckReads[1]));
        Assert.IsEmpty(announced);

        _gateway.AgentUpdates = UpdateSamples.Checked(UpdateResult.Installing, "0.2.1");
        _delay.Release(SettingsViewModel.CheckReads[1]);
        await Wait.Until(() => announced.Count == 1);

        Assert.AreEqual("Installing GrouPN 0.2.1. Your connection stays up.", announced[0]);
        Assert.AreEqual(UpdateTone.Progress, model.ResultTone);
        Assert.IsFalse(model.CheckNowCommand.CanExecute(null));
        Assert.IsFalse(_delay.PendingDurations.Contains(SettingsViewModel.CheckReads[2]));
    }
}
